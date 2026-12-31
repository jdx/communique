use super::super::preview::{Preview, preview};
use super::super::{Level, Report, Status, check, guide};
use super::*;
use crate::test_helpers::TempRepo;

fn repo() -> TempRepo {
    let repo = TempRepo::new();
    git(repo.path(), &["checkout", "-b", "main"], None).unwrap();
    commit(&repo, "chore: start");
    repo.tag("v1.0.0");
    repo
}

/// Commit a change of code.
fn commit(repo: &TempRepo, message: &str) -> String {
    let old = std::fs::read_to_string(repo.path().join("code")).unwrap_or_default();
    repo.write_file("code", &format!("{old}{message}\n"));
    commit_files(repo, message)
}

/// Commit only what was written before.
fn commit_files(repo: &TempRepo, message: &str) -> String {
    repo.commit(message);
    crate::git::verify_ref(repo.path(), "HEAD").unwrap()
}

fn next(repo: &TempRepo) -> Preview {
    preview(repo.path(), None, None).unwrap()
}

/// The changelog without its heading.
fn body(preview: &Preview) -> String {
    let markdown = preview.markdown(None);
    markdown.split_once("\n\n").unwrap().1.into()
}

/// Check a pull request with everything since `base`.
fn run(repo: &TempRepo, base: &str, title: &str, description: &str) -> Report {
    let change = Change {
        number: Some(99),
        title: Some(title.into()),
        description: description.into(),
        range: Some((base.into(), "HEAD".into())),
    };
    check(repo.path(), &change).unwrap()
}

fn errors(report: &Report) -> Vec<&str> {
    let errors = report.problems.iter().filter(|p| p.level == Level::Error);
    errors.map(|p| p.message.as_str()).collect()
}

#[test]
fn only_markdown_files_in_the_directory_count() {
    for (path, expected) in [
        ("changes/123.md", Some(Some(123))),
        ("changes/new-installer.md", Some(None)),
        ("changes/12a.md", Some(None)),
        ("changes/+12.md", Some(None)),
        ("changes/012.md", Some(None)),
        ("changes/0.md", Some(None)),
        ("changes/README.md", None),
        ("changes/a.txt", None),
        ("changes/sub/a.md", None),
        ("docs/changes/a.md", None),
    ] {
        assert_eq!(is_file(path).then(|| number(path)), expected, "{path}");
    }
}

#[test]
fn a_section_is_written_as_it_was_read() {
    let mut texts = entry::tests::examples(guide());
    texts.extend(
        [
            "- Added: One.\n- Part of #3\n- Part of #4",
            "- Part of #3\n- Part of #4",
            "- Breaking (experimental): One.\n  Package: core\n  Upgrade:\n\n  ```sh\n    x\n\n  y\n  ```\n\n- Fixed: Two.",
            "- Removed #3: One.\n  Upgrade: Do `this`.\n\n  ~~~\n  x\n  ~~~",
            "- Deprecated: One.\n  Upgrade: Two.\n  Removal: 2027-01-01\n  Package: core",
        ]
        .map(String::from),
    );
    assert!(texts.len() > 8);
    for text in texts {
        let section = entry::parse_file(&text).unwrap_or_else(|e| panic!("{e:?} in {text}"));
        assert_eq!(
            entry::parse_file(&section.to_string()).as_ref(),
            Ok(&section),
            "{text}"
        );
    }
}

#[test]
fn a_file_is_not_wrapped_so_its_words_are_free() {
    // In a description, `+` could end up at the beginning of a line.
    let text = "- Added: One + Fixed: two.";
    assert_eq!(entry::parse_file(text).unwrap().entries.len(), 1);
    for wrong in [
        "",
        "# Title\n\n- Added: One.",
        "Text.",
        "- Added: One.\n\nText.\n\n- Fixed: x",
    ] {
        assert!(entry::parse_file(wrong).is_err(), "{wrong}");
    }
}

#[test]
fn a_file_replaces_the_entries_of_its_pull_request() {
    let repo = repo();
    commit(
        &repo,
        "feat: a (#1)\n\n## Changelog\n\n- Added: Old.\n- Fixed: Old.\n",
    );
    commit(&repo, "fix: b (#2)");
    commit(&repo, "docs: c (#3)");
    commit(&repo, "feat: d (#4)");
    commit(&repo, "feat: e (#5)\n\n## Changelog\n\n- Added: E.\n");
    commit(&repo, "feat: f (#6)");
    for (number, text) in [
        (1, "- Changed: New.\n  Upgrade: Do this.\n"),
        (3, "## Changelog\n\n- Added: Docs.\n"),
        (4, "None\n"),
        (5, "- Foo: x\n"),
        (6, "Part of #1\n"),
    ] {
        repo.write_file(&format!("changes/{number}.md"), text);
    }
    let expected = "### Before you upgrade\n\n- New. Do this. (#1, #6)\n\n\
                    ### Added\n\n- E. (#5)\n- Docs. (#3)\n\n### Fixed\n\n- B (#2)\n";
    let check = |preview: Preview| {
        assert_eq!(body(&preview), expected);
        assert_eq!(preview.problems.len(), 1, "{:?}", preview.problems);
        assert!(preview.problems[0].starts_with("`changes/5.md` can't be read: `Foo`"));
        preview
    };
    // It works before the files are committed, and the commit adds nothing.
    let files: Vec<_> = check(next(&repo))
        .entries
        .into_iter()
        .map(|item| item.file)
        .collect();
    assert_eq!(files.iter().flatten().count(), 2, "{files:?}");
    commit_files(&repo, "fix: correct the changelog (#7)");
    let preview = check(next(&repo));
    let left_out: Vec<&str> = preview.left_out.iter().map(|l| l.reason.as_str()).collect();
    assert_eq!(
        left_out,
        [
            "it only changes files in `changes/`",
            "users don't notice it, says `changes/4.md`"
        ]
    );
}

#[test]
fn a_file_with_another_name_adds_entries() {
    let repo = repo();
    repo.write_file("changes/README.md", "Explains this.");
    repo.write_file("changes/one.md", "- Added: One.\n");
    assert_eq!(body(&next(&repo)), "### Added\n\n- One.\n");
    // The file speaks for its pull request, which needs no section.
    commit(&repo, "feat: a (#1)");
    repo.write_file("changes/two.md", "- Added: Two.\n");
    commit(&repo, "feat: b (#2)\n\n## Changelog\n\n- Fixed: Three.\n");
    // Whoever changes it later isn't its author.
    repo.write_file("changes/one.md", "- Added: One, corrected.\n");
    commit_files(&repo, "docs: c (#3)");
    repo.write_file("changes/wrong.md", "None\n");
    let preview = next(&repo);
    assert_eq!(
        body(&preview),
        "### Added\n\n- Two. (#2)\n- One, corrected. (#1)\n\n### Fixed\n\n- Three. (#2)\n"
    );
    assert_eq!(preview.problems.len(), 1, "{:?}", preview.problems);
    assert!(preview.problems[0].contains("named after a pull request"));
}

#[test]
fn a_release_uses_each_file_once() {
    let repo = repo();
    commit(&repo, "feat: a (#1)");
    repo.write_file("changes/1.md", "- Added: One.\n");
    repo.write_file("changes/two.md", "- Added: Two.\n");
    commit_files(&repo, "docs: b (#2)");
    repo.tag("v1.1.0");
    let old = next(&repo);
    assert_eq!(body(&old), "_No changes that users notice._\n");
    assert_eq!(old.problems.len(), 2, "{:?}", old.problems);
    assert!(old.problems[0].contains("#1 is already in v1.1.0"));
    assert!(old.problems[1].contains("it belongs to v1.1.0"));

    // The commit of a release can delete what it used.
    git(repo.path(), &["rm", "-r", "-q", "changes"], None).unwrap();
    commit(&repo, "feat: c (#3)");
    repo.write_file("changes/3.md", "- Added: Three.\n");
    repo.write_file("changes/two.md", "- Added: Another two.\n");
    commit_files(&repo, "docs: d (#4)");
    git(repo.path(), &["rm", "-r", "-q", "changes"], None).unwrap();
    commit(&repo, "chore: release v1.2.0");
    repo.tag("v1.2.0");
    let release = preview(repo.path(), Some("v1.2.0"), None).unwrap();
    assert_eq!(
        body(&release),
        "### Added\n\n- Another two. (#4)\n- Three. (#3)\n"
    );
    assert!(release.problems.is_empty(), "{:?}", release.problems);
    assert!(next(&repo).problems.is_empty());
}

#[test]
fn a_file_without_its_change_is_reported() {
    let repo = repo();
    commit(&repo, "feat: a (#1)");
    commit(&repo, "Revert \"feat: a\" (#2)\n\nReverts #1");
    repo.write_file("changes/1.md", "- Added: One.\n");
    repo.write_file("changes/8.md", "- Added: Eight.\n");
    let preview = next(&repo);
    assert_eq!(body(&preview), "_No changes that users notice._\n");
    let problems = preview.problems.join("\n");
    assert!(
        problems.contains("#8 isn't one of these changes"),
        "{problems}"
    );
    assert!(
        problems.contains("#2 reverted #1 before a release"),
        "{problems}"
    );
}

#[test]
fn a_file_speaks_for_a_whole_merge() {
    let repo = repo();
    let run = |args: &[&str]| git(repo.path(), args, None).unwrap();
    run(&["switch", "-q", "-c", "topic"]);
    commit(&repo, "feat: first try");
    repo.write_file("changes/topic.md", "- Added: One.\n");
    commit_files(&repo, "docs: describe it");
    commit(&repo, "fix: second try");
    run(&["switch", "-q", "main"]);
    let message = "Merge pull request #1 from x/topic\n\nfeat: topic";
    run(&["merge", "-q", "--no-ff", "-m", message, "topic"]);
    commit(&repo, "fix: other (#2)");
    let preview = next(&repo);
    assert_eq!(
        body(&preview),
        "### Added\n\n- One. (#1)\n\n### Fixed\n\n- Other (#2)\n"
    );
    assert!(
        preview
            .left_out
            .iter()
            .all(|l| l.reason == "`changes/topic.md` describes it"),
        "{:?}",
        preview.left_out
    );
    assert_eq!(preview.left_out.len(), 4);
}

#[test]
fn edit_starts_with_what_is_there() {
    let repo = repo();
    commit(&repo, "feat: released (#1)");
    repo.tag("v1.1.0");
    let section = "- Changed: Works differently, and this line is long enough to be wrapped.\n  Upgrade: Do this.\n";
    commit(
        &repo,
        "feat: a (#2)\n\n## Changelog\n\n- Changed: Works differently, and this line is long\n\
         enough to be wrapped.\nUpgrade: Do this.\n",
    );
    commit(&repo, "fix: don't stop (#3)");
    commit(&repo, "docs: b (#4)");
    commit(&repo, "feat!: c (#5)");
    commit(&repo, "fix: d (#6)\n\n## Changelog\n\n- Foo: x\n");
    commit(&repo, "feat: e\n\nSee merge request group/example!7");
    for (number, expected) in [
        ("2", section),
        ("#3", "- Fixed: Don't stop\n"),
        ("4", "None\n"),
        ("5", "- Breaking: C\n  Upgrade:\n"),
        ("6", "- Fixed: D\n"),
        ("!7", "- Added: E\n"),
    ] {
        let done = edit(repo.path(), number).unwrap();
        assert!(!done.existed);
        assert_eq!(done.warning.is_some(), number == "6", "{done:?}");
        let text = std::fs::read_to_string(repo.path().join(&done.path)).unwrap();
        assert_eq!(text, expected);
    }
    // Only the author knows what users have to do.
    let problems = next(&repo).problems.join("\n");
    assert!(
        problems.contains("`changes/5.md` can't be read: `Upgrade:` has no text"),
        "{problems}"
    );

    repo.write_file("changes/3.md", "mine");
    assert!(edit(repo.path(), "3").unwrap().existed);
    let text = std::fs::read_to_string(repo.path().join("changes/3.md")).unwrap();
    assert_eq!(text, "mine");

    for (number, expected) in [
        ("1", "already in v1.1.0"),
        ("99", "edit its description instead"),
        ("name", "isn't the number"),
    ] {
        let error = edit(repo.path(), number).unwrap_err().to_string();
        assert!(error.contains(expected), "{error}");
    }
}

#[test]
fn a_pull_request_can_have_its_entries_in_a_file() {
    let repo = repo();
    let base = commit(&repo, "feat: old (#1)");
    repo.write_file("changes/new.md", "- Added: One.\n");
    commit(&repo, "work");
    let report = run(&repo, &base, "feat: x", "Text.");
    assert_eq!(report.status, Status::Ok, "{report:?}");
    assert_eq!(report.message, "Found 1 changelog entry.");
    let both = run(&repo, &base, "feat: x", "## Changelog\n\n- Fixed: Two.\n");
    assert_eq!(both.entries.len(), 2);

    repo.write_file("changes/new.md", "- Breaking: One.\n  Upgrade: Two.\n");
    commit(&repo, "work");
    let report = run(&repo, &base, "feat: x", "Text.");
    assert!(
        errors(&report)[0].contains("the title has no `!`"),
        "{report:?}"
    );
    assert_eq!(run(&repo, &base, "feat!: x", "Text.").status, Status::Ok);

    repo.write_file("changes/new.md", "- Added One.\n");
    commit(&repo, "work");
    let report = run(&repo, &base, "feat: x", "Text.");
    assert_eq!(errors(&report).len(), 1, "{report:?}");
    assert!(errors(&report)[0].starts_with("`changes/new.md` can't be read"));

    // A file that is named after the pull request itself comes first.
    git(repo.path(), &["rm", "-q", "changes/new.md"], None).unwrap();
    repo.write_file("changes/99.md", "- Added: From the file.\n");
    commit(&repo, "work");
    let report = run(&repo, &base, "feat: x", "## Changelog\n\n- Fixed: Two.\n");
    assert_eq!(report.entries.len(), 1);
    assert_eq!(report.entries[0].text, "From the file.");
}

#[test]
fn corrections_are_checked_but_are_not_entries_of_their_own() {
    let repo = repo();
    commit(&repo, "feat: released (#1)");
    repo.tag("v1.1.0");
    repo.write_file("changes/old.md", "- Added: Old.\n");
    let base = commit(&repo, "feat: new (#2)");
    repo.write_file("changes/2.md", "- Breaking: New.\n  Upgrade: Do this.\n");
    repo.write_file("changes/old.md", "- Added: Better.\n");
    commit_files(&repo, "work");
    // Whatever the title is, it isn't about this pull request.
    for title in ["fix: x", "docs: x"] {
        let report = run(&repo, &base, title, "Text.");
        assert_eq!(report.status, Status::Ok, "{report:?}");
        assert!(report.message.contains("only files in `changes/`"));
    }
    commit(&repo, "work");
    let report = run(&repo, &base, "fix: x", "Text.");
    assert!(
        errors(&report)[0].contains("no `## Changelog` section"),
        "{report:?}"
    );

    repo.write_file("changes/1.md", "- Added: Too late.\n");
    repo.write_file("changes/2.md", "Part of #1\n");
    commit_files(&repo, "work");
    let report = run(&repo, &base, "docs: x", "Text.");
    let errors = errors(&report).join("\n");
    assert!(
        errors.contains("`changes/1.md` isn't possible: #1 is already in v1.1.0"),
        "{errors}"
    );
    assert!(errors.contains("#1 is already released"), "{errors}");
}

#[test]
fn announcements_can_stand_in_files() {
    let repo = repo();
    let text = "- Deprecated: Old.\n  Upgrade: Use the new one.\n  Removal: 1.2.0\n";
    commit(&repo, "feat: a (#1)");
    repo.write_file("changes/1.md", text);
    repo.write_file("changes/two.md", text);
    commit(&repo, "feat: b (#2)");
    commit(
        &repo,
        &format!("feat: c (#3)\n\n## Changelog\n\n{}", text.replace("  ", "")),
    );
    repo.write_file("changes/3.md", "- Added: No longer deprecated.\n");
    commit_files(&repo, "docs: d (#4)");
    git(repo.path(), &["rm", "-r", "-q", "changes"], None).unwrap();
    commit(&repo, "chore: release v1.2.0");
    repo.tag("v1.2.0");

    let due = |repo| {
        let mut due: Vec<u64> = next(repo).removals_due.iter().map(|r| r.change).collect();
        due.sort();
        due
    };
    assert_eq!(due(&repo), [1, 2]);
    for (number, status) in [
        (1, Status::Ok),
        (2, Status::Ok),
        (3, Status::Failed),
        (4, Status::Failed),
    ] {
        let section = format!("## Changelog\n\n- Removed #{number}: Gone.\n");
        let report = run(&repo, "HEAD", "feat: x", &section);
        assert_eq!(report.status, status, "{number}: {report:?}");
    }
    // The removal can stand in a file too.
    commit(&repo, "feat: e (#5)");
    repo.write_file("changes/5.md", "- Removed #1: Gone.\n");
    assert_eq!(due(&repo), [2]);
    commit_files(&repo, "docs: f (#6)");
    repo.tag("v1.3.0");
    assert_eq!(due(&repo), [2]);
}

#[test]
fn a_file_goes_with_its_reverted_change() {
    let repo = repo();
    repo.write_file("changes/topic.md", "- Added: One.\n");
    commit(&repo, "feat: a (#1)");
    commit(&repo, "Revert \"feat: a\" (#2)\n\nReverts #1");
    let left = next(&repo);
    assert_eq!(body(&left), "_No changes that users notice._\n");
    assert!(left.problems[0].contains("`changes/topic.md` can be deleted"));

    // The revert can delete the file, and be the release itself.
    git(repo.path(), &["rm", "-r", "-q", "changes"], None).unwrap();
    repo.write_file("changes/README.md", "Text.");
    git(repo.path(), &["add", "."], None).unwrap();
    git(repo.path(), &["commit", "-q", "--amend", "--no-edit"], None).unwrap();
    repo.tag("v1.1.0");
    let release = preview(repo.path(), Some("v1.1.0"), None).unwrap();
    assert_eq!(body(&release), "_No changes that users notice._\n");
    assert!(release.problems.is_empty(), "{:?}", release.problems);
}

#[test]
fn a_release_may_delete_the_files_of_the_last_one() {
    let repo = repo();
    commit(&repo, "feat: a (#1)");
    repo.write_file("changes/1.md", "- Added: One.\n");
    repo.write_file("changes/two.md", "- Added: Two.\n");
    commit_files(&repo, "docs: b (#2)");
    repo.tag("v1.1.0");
    git(repo.path(), &["rm", "-r", "-q", "changes"], None).unwrap();
    commit(&repo, "fix: c (#3)");
    repo.tag("v1.2.0");
    let release = preview(repo.path(), Some("v1.2.0"), None).unwrap();
    assert_eq!(body(&release), "### Fixed\n\n- C (#3)\n");
    assert!(release.problems.is_empty(), "{:?}", release.problems);
}

#[test]
fn the_file_of_a_pull_request_is_known_before_its_number() {
    let repo = repo();
    let base = commit(&repo, "feat: old (#1)");
    repo.write_file("changes/99.md", "- Added: Numbered.\n");
    repo.write_file("changes/alpha.md", "- Added: Named.\n");
    commit(&repo, "work");
    let mut change = Change {
        number: Some(99),
        title: Some("feat: x".into()),
        description: "## Changelog\n\n- Fixed: Replaced.\n".into(),
        range: Some((base, "HEAD".into())),
    };
    for number in [Some(99), None] {
        change.number = number;
        let report = check(repo.path(), &change).unwrap();
        let texts: Vec<&str> = report.entries.iter().map(|e| e.text.as_str()).collect();
        assert_eq!(texts, ["Numbered.", "Named."], "{number:?}: {report:?}");
    }
    // For a merged one, it's a correction.
    repo.write_file("changes/1.md", "- Added: Better.\n");
    git(
        repo.path(),
        &["rm", "-q", "changes/99.md", "changes/alpha.md"],
        None,
    )
    .unwrap();
    commit(&repo, "work");
    let report = check(repo.path(), &change).unwrap();
    assert_eq!(report.entries[0].text, "Replaced.");
}

#[test]
fn a_file_of_a_release_can_not_be_edited() {
    let repo = repo();
    repo.write_file("changes/two.md", "- Added: Two.\n");
    let base = commit(&repo, "feat: a (#1)");
    repo.tag("v1.1.0");
    repo.write_file("changes/two.md", "- Added: Two, corrected.\n");
    commit_files(&repo, "work");
    let report = run(&repo, &base, "docs: x", "Text.");
    assert!(
        errors(&report)[0].contains("it belongs to v1.1.0"),
        "{report:?}"
    );

    // It can be deleted, and then the name is free.
    git(repo.path(), &["rm", "-q", "changes/two.md"], None).unwrap();
    let base = commit_files(&repo, "work");
    assert_eq!(run(&repo, "v1.1.0", "fix: x", "Text.").status, Status::Ok);
    repo.write_file("changes/two.md", "- Added: Another.\n");
    commit(&repo, "work");
    assert_eq!(run(&repo, &base, "feat: x", "Text.").status, Status::Ok);
}

#[test]
fn only_files_with_entries_need_no_entry() {
    let repo = repo();
    repo.write_file("changes/README.md", "Text.");
    commit_files(&repo, "work");
    let report = run(&repo, "v1.0.0", "fix: x", "Text.");
    assert!(
        errors(&report)[0].contains("no `## Changelog` section"),
        "{report:?}"
    );
}

#[test]
fn edit_names_the_file_that_has_the_entries() {
    let repo = repo();
    repo.write_file("changes/topic.md", "- Added: One.\n");
    commit(&repo, "feat: a (#1)");
    commit(&repo, "feat: b (#2)");
    let done = edit(repo.path(), "1").unwrap();
    assert_eq!(
        (done.path.as_str(), done.existed),
        ("changes/topic.md", true)
    );
    assert!(!repo.path().join("changes/1.md").exists());
    assert_eq!(edit(repo.path(), "2").unwrap().path, "changes/2.md");
}

#[test]
fn an_announcement_is_what_its_release_had() {
    let repo = repo();
    let text = "- Deprecated: Old.\n  Upgrade: Use the new one.\n  Removal: 1.2.0\n";
    commit(&repo, "feat: a (#1)");
    repo.write_file("changes/1.md", text);
    repo.write_file("changes/two.md", "- Added: Two.\n");
    commit(&repo, "feat: b (#2)");
    repo.tag("v1.1.0");
    // These edits came too late.
    repo.write_file("changes/1.md", "- Added: One.\n");
    repo.write_file("changes/two.md", text);
    commit(&repo, "feat: c (#3)");
    repo.tag("v1.2.0");
    let due: Vec<u64> = next(&repo).removals_due.iter().map(|r| r.change).collect();
    assert_eq!(due, [1]);
    for (number, status) in [(1, Status::Ok), (2, Status::Failed)] {
        let section = format!("## Changelog\n\n- Removed #{number}: Gone.\n");
        assert_eq!(
            run(&repo, "HEAD", "feat: x", &section).status,
            status,
            "{number}"
        );
    }
}

#[test]
fn a_file_that_can_not_be_read_hides_no_reminder() {
    let repo = repo();
    commit(
        &repo,
        "feat: a (#1)\n\n## Changelog\n\n- Deprecated: Old.\nUpgrade: Use the new one.\nRemoval: 2020-01-01\n",
    );
    repo.write_file("changes/1.md", "- Foo: x\n");
    let preview = next(&repo);
    assert_eq!(preview.problems.len(), 1);
    assert_eq!(preview.removals_due.len(), 1);
}

#[test]
fn a_reverted_correction_does_not_count() {
    let text = "- Deprecated: Old.\n  Upgrade: Use the new one.\n  Removal: 1.2.0\n";
    let due = |repo: &TempRepo| next(repo).removals_due.len();
    for (message, in_file, expected) in [
        ("feat: a (#1)".to_string(), text, 0),
        (
            format!("feat: a (#1)\n\n## Changelog\n\n{}", text.replace("  ", "")),
            "- Added: One.\n",
            1,
        ),
    ] {
        // Reverted after the release, or already before it.
        for is_early in [false, true] {
            let repo = repo();
            commit(&repo, &message);
            repo.write_file("changes/1.md", in_file);
            commit_files(&repo, "docs: b (#2)");
            if !is_early {
                repo.tag("v1.2.0");
                assert_eq!(due(&repo), 1 - expected);
            }
            git(repo.path(), &["rm", "-r", "-q", "changes"], None).unwrap();
            commit_files(&repo, "Revert \"docs: b\" (#3)\n\nReverts #2");
            repo.tag(if is_early { "v1.2.0" } else { "v1.3.0" });
            assert_eq!(due(&repo), expected, "{message}");
            if is_early {
                let report = run(
                    &repo,
                    "HEAD",
                    "feat: x",
                    "## Changelog\n\n- Removed #1: Gone.\n",
                );
                assert_eq!(report.status == Status::Ok, expected == 1, "{report:?}");
            }
        }
    }
}

#[test]
fn an_old_file_does_not_come_back() {
    let repo = repo();
    commit(&repo, "feat: a (#1)");
    let text = "- Deprecated: Old.\n  Upgrade: Use the new one.\n  Removal: 1.2.0\n";
    repo.write_file("changes/1.md", text);
    commit_files(&repo, "docs: b (#2)");
    git(repo.path(), &["rm", "-r", "-q", "changes"], None).unwrap();
    commit_files(&repo, "docs: c (#3)");
    repo.write_file("changes/1.md", "- Foo: x\n");
    commit_files(&repo, "docs: d (#4)");
    repo.tag("v1.2.0");
    assert!(next(&repo).removals_due.is_empty());
    let report = run(
        &repo,
        "HEAD",
        "feat: x",
        "## Changelog\n\n- Removed #1: Gone.\n",
    );
    assert_eq!(report.status, Status::Failed);
}

#[test]
fn a_name_that_is_used_again_belongs_to_another_file() {
    let repo = repo();
    repo.write_file("changes/topic.md", "- Added: One.\n");
    commit(&repo, "feat: a (#1)");
    repo.write_file("changes/topic.md", "- Added: One, corrected.\n");
    commit_files(&repo, "docs: b (#2)");
    git(repo.path(), &["rm", "-r", "-q", "changes"], None).unwrap();
    commit_files(&repo, "docs: c (#3)");
    let text = "- Deprecated: Old.\n  Upgrade: Use the new one.\n  Removal: 1.2.0\n";
    repo.write_file("changes/topic.md", text);
    commit(&repo, "feat: d (#4)");
    repo.tag("v1.2.0");
    let due: Vec<u64> = next(&repo).removals_due.iter().map(|r| r.change).collect();
    assert_eq!(due, [4]);
    for (number, status) in [(1, Status::Failed), (4, Status::Ok)] {
        let section = format!("## Changelog\n\n- Removed #{number}: Gone.\n");
        assert_eq!(
            run(&repo, "HEAD", "feat: x", &section).status,
            status,
            "{number}"
        );
    }
}

#[test]
fn a_correction_after_the_release_changes_nothing() {
    let repo = repo();
    let text = "- Deprecated: Old.\n  Upgrade: Use the new one.\n  Removal: 1.2.0\n";
    commit(&repo, "feat: a (#1)");
    commit(&repo, "feat: b (#2)");
    repo.write_file("changes/1.md", text);
    commit_files(&repo, "docs: c (#3)");
    repo.tag("v1.1.0");
    git(repo.path(), &["rm", "-r", "-q", "changes"], None).unwrap();
    commit_files(&repo, "chore: clean up (#4)");
    repo.tag("v1.2.0");

    let is_due = |repo: &TempRepo| {
        let due: Vec<u64> = next(repo).removals_due.iter().map(|r| r.change).collect();
        assert_eq!(due, [1]);
        for (number, status) in [(1, Status::Ok), (2, Status::Failed)] {
            let section = format!("## Changelog\n\n- Removed #{number}: Gone.\n");
            assert_eq!(
                run(repo, "HEAD", "feat: x", &section).status,
                status,
                "{number}"
            );
        }
    };
    is_due(&repo);
    repo.write_file("changes/2.md", text);
    for late in ["- Foo: x\n", "- Added: One.\n"] {
        repo.write_file("changes/1.md", late);
        commit_files(&repo, "docs: too late (#5)");
        is_due(&repo);
    }
    git(repo.path(), &["rm", "-r", "-q", "changes"], None).unwrap();
    commit_files(&repo, "Revert \"docs: too late\" (#6)\n\nReverts #5");
    is_due(&repo);
}

#[test]
fn a_correction_deleted_before_the_release_does_not_come_back() {
    let repo = repo();
    let text = "- Deprecated: Old.\n  Upgrade: Use the new one.\n  Removal: 1.2.0\n";
    commit(&repo, "feat: a (#1)");
    repo.write_file("changes/1.md", text);
    commit_files(&repo, "docs: b (#2)");
    git(repo.path(), &["rm", "-r", "-q", "changes"], None).unwrap();
    commit(&repo, "docs: c (#3)");
    commit(&repo, "docs: d (#4)");
    repo.tag("v1.2.0");
    let check = |repo: &TempRepo| {
        assert!(next(repo).removals_due.is_empty());
        let report = run(
            repo,
            "HEAD",
            "feat: x",
            "## Changelog\n\n- Removed #1: Gone.\n",
        );
        assert_eq!(report.status, Status::Failed);
    };
    check(&repo);
    repo.write_file("changes/1.md", text);
    commit_files(&repo, "docs: too late (#5)");
    check(&repo);
}

#[test]
fn a_correction_can_wait_for_its_pull_request() {
    let repo = repo();
    let text = "- Deprecated: Old.\n  Upgrade: Use the new one.\n  Removal: 1.2.0\n";
    repo.write_file("changes/2.md", text);
    commit(&repo, "feat: a (#1)");
    repo.tag("v1.1.0");
    commit(&repo, "feat: b (#2)");
    repo.tag("v1.2.0");
    let release = preview(repo.path(), Some("v1.2.0"), None).unwrap();
    assert_eq!(release.entries[0].entry.text, "Old.");
    let due: Vec<u64> = next(&repo).removals_due.iter().map(|r| r.change).collect();
    assert_eq!(due, [2]);
    let report = run(
        &repo,
        "HEAD",
        "feat: x",
        "## Changelog\n\n- Removed #2: Gone.\n",
    );
    assert_eq!(report.status, Status::Ok, "{report:?}");
}

#[test]
fn removals_are_found_with_any_spacing() {
    for (announced, removed) in [
        (
            "-  Deprecated: Old.\n  Upgrade: Use the new one.\n   Removal:  1.1.0",
            "-  Removed #1: Gone.",
        ),
        (
            "-\tDeprecated: Old.\n\tUpgrade: Use the new one.\n\tremoval:\t1.1.0",
            "*\tRemoved #1: Gone.",
        ),
    ] {
        for in_files in [false, true] {
            let repo = repo();
            let add = |number: u64, text: &str| {
                if in_files {
                    commit(&repo, &format!("feat: x (#{number})"));
                    repo.write_file(&format!("changes/{number}.md"), text);
                    commit_files(&repo, "docs: y");
                } else {
                    commit(
                        &repo,
                        &format!("feat: x (#{number})\n\n## Changelog\n\n{text}"),
                    );
                }
            };
            add(1, announced);
            repo.tag("v1.1.0");
            assert_eq!(next(&repo).removals_due.len(), 1, "{announced} {in_files}");
            add(2, removed);
            repo.tag("v1.2.0");
            assert!(next(&repo).removals_due.is_empty(), "{removed} {in_files}");
        }
    }
}

#[test]
fn a_removal_needs_no_bullet() {
    let repo = repo();
    let text = "Deprecated: Old.\nUpgrade: Use the new one.\nRemoval: 1.1.0\n";
    commit(&repo, &format!("feat: a (#1)\n\n## Changelog\n\n{text}"));
    commit(&repo, "feat: b (#2)");
    repo.write_file("changes/2.md", text);
    commit_files(&repo, "docs: c");
    repo.tag("v1.1.0");
    assert_eq!(next(&repo).removals_due.len(), 2);
    commit(
        &repo,
        "feat!: d (#3)\n\n## Changelog\n\nRemoved #1: Gone.\n",
    );
    repo.write_file("changes/gone.md", "Removed #2: Gone.\n");
    commit_files(&repo, "feat: e (#4)");
    assert!(next(&repo).removals_due.is_empty());
    repo.tag("v1.2.0");
    assert!(next(&repo).removals_due.is_empty());
}

#[test]
fn a_change_reverted_before_its_release_announced_nothing() {
    let text = "- Deprecated: Old.\n  Upgrade: Use the new one.\n  Removal: 1.1.0\n";
    for in_file in [false, true] {
        let repo = repo();
        if in_file {
            repo.write_file("changes/topic.md", text);
            commit(&repo, "feat: a (#1)");
        } else {
            let text = text.replace("  ", "");
            commit(&repo, &format!("feat: a (#1)\n\n## Changelog\n\n{text}"));
        }
        // It leaves the file.
        commit(&repo, "Revert \"feat: a\" (#2)\n\nReverts #1");
        repo.tag("v1.1.0");
        assert!(next(&repo).removals_due.is_empty());
        let report = run(
            &repo,
            "HEAD",
            "feat: x",
            "## Changelog\n\n- Removed #1: Gone.\n",
        );
        assert_eq!(report.status, Status::Failed, "{in_file}");
    }
}

#[test]
fn a_file_can_be_created_in_a_merge() {
    let repo = repo();
    let run = |args: &[&str]| git(repo.path(), args, None).unwrap();
    run(&["switch", "-q", "-c", "topic"]);
    commit(&repo, "feat: first try");
    run(&["switch", "-q", "main"]);
    repo.write_file("other", "x");
    commit_files(&repo, "docs: other");
    run(&["merge", "-q", "--no-ff", "--no-commit", "topic"]);
    repo.write_file("changes/topic.md", "- Added: One.\n");
    commit_files(&repo, "Merge pull request #1 from x/topic\n\nfeat: topic");
    assert_eq!(body(&next(&repo)), "### Added\n\n- One. (#1)\n");
}

#[test]
fn a_number_has_only_one_name() {
    let repo = repo();
    let base = commit(&repo, "feat: a (#1)");
    repo.write_file("changes/001.md", "- Added: Wrong.\n");
    repo.write_file("changes/1.md", "- Added: Right.\n");
    let both = next(&repo);
    assert_eq!(body(&both), "### Added\n\n- Right. (#1)\n");
    assert_eq!(both.problems.len(), 1, "{:?}", both.problems);
    assert!(both.problems[0].contains("`changes/001.md` can't be read: To correct"));
    commit_files(&repo, "work");
    let report = run(&repo, &base, "docs: x", "Text.");
    assert_eq!(errors(&report).len(), 1, "{report:?}");
    assert!(errors(&report)[0].contains("without zeros in front"));
    assert_eq!(edit(repo.path(), "1").unwrap().path, "changes/1.md");

    // One with a wrong name has no entries that count, also not for its own pull request.
    repo.write_file("changes/003.md", "- Added: Wrong.\n");
    commit(&repo, "feat: b (#3)");
    let done = edit(repo.path(), "3").unwrap();
    assert_eq!((done.path.as_str(), done.existed), ("changes/3.md", false));
}

#[test]
fn a_reverted_correction_is_not_in_the_preview() {
    let repo = repo();
    commit(&repo, "feat: a (#1)\n\n## Changelog\n\n- Added: One.\n");
    repo.write_file("changes/1.md", "None\n");
    commit_files(&repo, "docs: b (#2)");
    assert_eq!(body(&next(&repo)), "_No changes that users notice._\n");
    // The revert can delete the file and be the release itself.
    git(repo.path(), &["rm", "-r", "-q", "changes"], None).unwrap();
    commit_files(&repo, "Revert \"docs: b\" (#3)\n\nReverts #2");
    repo.tag("v1.1.0");
    let release = preview(repo.path(), Some("v1.1.0"), None).unwrap();
    assert_eq!(body(&release), "### Added\n\n- One. (#1)\n");
    assert!(release.problems.is_empty(), "{:?}", release.problems);
}

#[test]
fn a_file_that_is_not_committed_is_new() {
    let repo = repo();
    repo.write_file("changes/old.md", "- Added: Old.\n");
    commit(&repo, "feat: a (#1)");
    repo.tag("v1.1.0");
    commit(&repo, "feat: b (#2)");
    repo.write_file("changes/2.md", "- Added: First try.\n");
    repo.write_file("changes/topic.md", "- Added: Topic.\n");
    commit_files(&repo, "docs: c (#3)");
    git(repo.path(), &["rm", "-r", "-q", "changes"], None).unwrap();
    commit_files(&repo, "Revert \"docs: c\" (#4)\n\nReverts #3");
    repo.write_file("changes/2.md", "- Added: Second try.\n");
    repo.write_file("changes/old.md", "- Added: Name of a release.\n");
    repo.write_file("changes/topic.md", "- Added: Name of a reverted one.\n");
    let preview = next(&repo);
    assert_eq!(
        body(&preview),
        "### Added\n\n- Name of a release.\n- Name of a reverted one.\n- Second try. (#2)\n"
    );
    assert!(preview.problems.is_empty(), "{:?}", preview.problems);
}

#[test]
fn a_correction_that_a_revert_leaves_still_counts() {
    let repo = repo();
    commit(&repo, "feat: a (#1)");
    repo.write_file("changes/1.md", "- Added: First.\n");
    commit(&repo, "docs: b (#2)");
    commit(&repo, "Revert \"docs: b\" (#3)\n\nReverts #2");
    assert_eq!(body(&next(&repo)), "### Added\n\n- First. (#1)\n");
    let text = "- Deprecated: Old.\n  Upgrade: Use the new one.\n  Removal: 1.1.0\n";
    repo.write_file("changes/1.md", text);
    commit_files(&repo, "docs: c (#4)");
    let edited = next(&repo);
    assert_eq!(edited.entries[0].entry.text, "Old.");
    assert!(edited.problems.is_empty(), "{:?}", edited.problems);
    // The check and the reminders agree after the release, also once the file is gone.
    repo.tag("v1.1.0");
    git(repo.path(), &["rm", "-r", "-q", "changes"], None).unwrap();
    commit_files(&repo, "chore: clean up (#5)");
    assert_eq!(next(&repo).removals_due.len(), 1);
    let report = run(
        &repo,
        "HEAD",
        "feat: x",
        "## Changelog\n\n- Removed #1: Gone.\n",
    );
    assert_eq!(report.status, Status::Ok, "{report:?}");
}

#[test]
fn any_revert_can_take_a_correction_back() {
    let repo = repo();
    commit(&repo, "feat: a (#1)\n\n## Changelog\n\n- Added: One.\n");
    repo.write_file("changes/1.md", "None\n");
    commit_files(&repo, "docs: b (#2)");
    commit(&repo, "Revert \"docs: b\" (#3)\n\nReverts #2");
    assert_eq!(body(&next(&repo)), "_No changes that users notice._\n");
    git(repo.path(), &["rm", "-r", "-q", "changes"], None).unwrap();
    commit_files(&repo, "Revert \"docs: b\" (#4)\n\nReverts #2");
    repo.tag("v1.1.0");
    let release = preview(repo.path(), Some("v1.1.0"), None).unwrap();
    assert_eq!(body(&release), "### Added\n\n- One. (#1)\n");
}

#[test]
fn merging_a_revert_decides_if_a_correction_is_left() {
    for is_kept in [true, false] {
        let repo = repo();
        let git = |args: &[&str]| git(repo.path(), args, None).unwrap();
        commit(&repo, "feat: a (#1)\n\n## Changelog\n\n- Added: One.\n");
        repo.write_file("changes/1.md", "- Added: Two.\n");
        commit_files(&repo, "docs: b (#2)");
        let main = git(&["branch", "--show-current"]);
        // The branch does the opposite of the merge.
        git(&["switch", "-q", "-c", "revert"]);
        if is_kept {
            git(&["rm", "-r", "-q", "changes"]);
        }
        commit(&repo, "Revert \"docs: b\"\n\nReverts #2");
        git(&["switch", "-q", main.trim()]);
        git(&["merge", "-q", "--no-ff", "--no-commit", "revert"]);
        if is_kept {
            repo.write_file("changes/1.md", "- Added: Two.\n");
        } else {
            git(&["rm", "-r", "-q", "changes"]);
        }
        commit_files(&repo, "Merge pull request #3 from jdx/revert");
        repo.tag("v1.1.0");
        let release = preview(repo.path(), Some("v1.1.0"), None).unwrap();
        let text = if is_kept { "Two" } else { "One" };
        assert_eq!(body(&release), format!("### Added\n\n- {text}. (#1)\n"));
    }
}

#[test]
fn a_correction_that_the_release_has_was_not_taken_back() {
    let repo = repo();
    let git = |args: &[&str]| git(repo.path(), args, None).unwrap();
    commit(&repo, "feat: a (#1)");
    let text = "- Deprecated: Old.\n  Upgrade: Use the new one.\n  Removal: 1.1.0\n";
    repo.write_file("changes/1.md", text);
    commit_files(&repo, "docs: b (#2)");
    let main = git(&["branch", "--show-current"]);
    // The branch brings the file back when it merges the main one, which then follows it.
    git(&["switch", "-q", "-c", "revert"]);
    git(&["rm", "-r", "-q", "changes"]);
    commit_files(&repo, "Revert \"docs: b\"\n\nReverts #2");
    git(&["switch", "-q", main.trim()]);
    commit(&repo, "fix: c (#3)");
    git(&["switch", "-q", "revert"]);
    git(&["merge", "-q", "--no-ff", "--no-commit", main.trim()]);
    repo.write_file("changes/1.md", text);
    commit_files(&repo, "Merge branch 'main' into revert");
    git(&["switch", "-q", main.trim()]);
    git(&["merge", "-q", "--ff-only", "revert"]);
    let entries = next(&repo).entries;
    let texts: Vec<&str> = entries.iter().map(|e| e.entry.text.as_str()).collect();
    assert!(texts.contains(&"Old."), "{texts:?}");

    // The files can be deleted after the release, or by the release itself.
    repo.tag("v1.1.0");
    git(&["rm", "-r", "-q", "changes"]);
    commit_files(&repo, "chore: clean up (#4)");
    for is_in_release in [false, true] {
        if is_in_release {
            git(&["tag", "-d", "v1.1.0"]);
            repo.tag("v1.1.0");
            let release = preview(repo.path(), Some("v1.1.0"), None).unwrap();
            assert!(release.entries.iter().any(|e| e.entry.text == "Old."));
        }
        assert_eq!(next(&repo).removals_due.len(), 1);
        let removed = "## Changelog\n\n- Removed #1: Gone.\n";
        let report = run(&repo, "HEAD", "feat: x", removed);
        assert_eq!(report.status, Status::Ok, "{report:?}");
    }

    // A revert after the release still takes it back.
    commit(&repo, "Revert \"docs: b\" (#5)\n\nReverts #2");
    assert!(next(&repo).removals_due.is_empty());
}
