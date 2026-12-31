use super::*;
use crate::test_helpers::TempRepo;

fn repo() -> TempRepo {
    let repo = TempRepo::new();
    commit(&repo, "chore: start");
    repo.tag("v1.0.0");
    repo
}

/// Commit a change to a file of its own.
fn commit(repo: &TempRepo, message: &str) -> String {
    let name = format!("src/{}", message.len());
    let old = std::fs::read_to_string(repo.path().join(&name)).unwrap_or_default();
    repo.write_file(&name, &format!("{old}{message}\n"));
    repo.commit(message);
    crate::git::verify_ref(repo.path(), "HEAD").unwrap()
}

fn git(repo: &TempRepo, args: &[&str]) {
    let output = std::process::Command::new("git")
        .args(args)
        .current_dir(repo.path())
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
}

fn next(repo: &TempRepo) -> Preview {
    preview(repo.path(), None, None).unwrap()
}

/// The changelog without its heading.
fn body(preview: &Preview) -> String {
    let markdown = preview.markdown(None);
    markdown.split_once("\n\n").unwrap().1.into()
}

fn reasons(preview: &Preview) -> Vec<String> {
    let reason = |l: &LeftOut| format!("{}: {}", l.title, l.reason);
    preview.left_out.iter().map(reason).collect()
}

#[test]
fn entries_are_sorted_by_what_readers_need_first() {
    let repo = repo();
    commit(
        &repo,
        "feat!: one (#1)\n\n## Changelog\n\n\
         - Fixed: Fixed text.\n\
         - Breaking (experimental): Experimental text.\nUpgrade: Do that.\n\
         - Changed: Changed text\nUpgrade: Run this.\n\n  ```sh\n  example run\n  ```\n\n\
         - Breaking: Breaking text.\nUpgrade: Do this.\n",
    );
    commit(
        &repo,
        "feat: two (#2)\n\n## Changelog\n\n\
         - Deprecated: Old text.\nUpgrade: Use the new one.\nRemoval: 3.0.0\n\
         - Added: Added text.\nPackage: example-core\n\
         - Security: Security text.\n\
         - Changed: Faster.\n",
    );
    let preview = next(&repo);
    assert!(preview.problems.is_empty(), "{:?}", preview.problems);
    assert_eq!(
        body(&preview),
        "\
### Before you upgrade

- **Breaking:** Breaking text. Do this. (#1)
- Changed text. Run this. (#1)

  ```sh
  example run
  ```

- **Experimental:** Experimental text. Do that. (#1)

### Security

- Security text. (#2)

### Added

- `example-core`: Added text. (#2)

### Changed

- Faster. (#2)

### Deprecated

- Old text. Use the new one. Removal planned for 3.0.0. (#2)

### Fixed

- Fixed text. (#1)
"
    );
}

#[test]
fn a_change_without_an_entry_is_listed_with_its_title() {
    let repo = repo();
    for title in [
        "feat(cli): add `a<b>` and <c> (#1)",
        "fix: don't stop (#2)",
        "perf: hk.pkl loads faster (#3)",
        "security: x (#4)",
        "Update something (#5)",
        "feat!: y (#6)",
        "docs: z (#7)",
    ] {
        commit(&repo, title);
    }
    let sha = commit(&repo, "fix: no number");
    let preview = next(&repo);
    let text = body(&preview);
    for line in [
        "### Before you upgrade\n\n- **Breaking:** Y (#6)\n",
        "### Security\n\n- X (#4)\n",
        "### Added\n\n- Add `a<b>` and \\<c> (#1)\n",
        "### Changed\n\n- Update something (#5)\n- hk.pkl loads faster (#3)\n",
        &format!(
            "### Fixed\n\n- No number ({})\n- Don't stop (#2)\n",
            &sha[..7]
        ),
    ] {
        assert!(text.contains(line), "expected {line} in {text}");
    }
    assert_eq!(
        reasons(&preview),
        ["z: users normally don't notice the type `docs`"].map(|r| format!("docs: {r}"))
    );
    assert!(preview.entries.iter().all(|item| item.from_title));
}

#[test]
fn a_section_that_cannot_be_read_is_reported() {
    let repo = repo();
    commit(&repo, "fix: x (#1)\n\n## Changelog\n\n- Foo: y\n");
    let preview = next(&repo);
    assert_eq!(body(&preview), "### Fixed\n\n- X (#1)\n");
    assert_eq!(preview.problems.len(), 1);
    assert!(preview.problems[0].contains("section of #1"));
}

#[test]
fn dependency_updates_are_left_out() {
    let repo = repo();
    let update = |message: &str| {
        repo.write_file("Cargo.lock", message);
        repo.commit(message);
    };
    // The text of a dependency isn't an entry.
    update("fix(deps): update a (#1)\n\n## Changelog\n\n- Foo: y\n");
    let preview = next(&repo);
    assert_eq!(body(&preview), "_Only dependency updates._\n");
    assert!(preview.problems.is_empty(), "{:?}", preview.problems);

    update("fix(deps): update b for RUSTSEC-2026-0001 (#2)");
    commit(&repo, "fix(deps): say why an update is missing (#3)");
    assert_eq!(
        body(&next(&repo)),
        "### Security\n\n- Update b for RUSTSEC-2026-0001 (#2)\n\n\
         ### Fixed\n\n- Say why an update is missing (#3)\n"
    );

    update("fix(deps)!: update c for CVE-2026-0001 (#4)");
    let text = body(&next(&repo));
    assert!(
        text.starts_with(
            "### Before you upgrade\n\n- **Breaking:** Update c for CVE-2026-0001 (#4)\n"
        ),
        "{text}"
    );
}

#[test]
fn a_part_adds_its_number_to_the_entry() {
    let repo = repo();
    commit(
        &repo,
        "feat: x (#1)\n\n## Changelog\n\n- Added: One.\n- Fixed: Two.\n",
    );
    commit(&repo, "fix: x (#2)\n\n## Changelog\n\nPart of #1\n");
    commit(&repo, "fix: x (#3)\n\n## Changelog\n\nPart of #2\n");
    commit(&repo, "fix: x (#4)\n\n## Changelog\n\nPart of #99\n");
    commit(&repo, "fix: x (#5)\n\n## Changelog\n\nNone\n");
    commit(&repo, "fix: x (#6)\n\n## Changelog\n\nPart of #5\n");
    let preview = next(&repo);
    assert_eq!(
        body(&preview),
        "### Added\n\n- One. (#1, #2, #3)\n\n### Fixed\n\n- Two. (#1, #2, #3)\n"
    );
    assert_eq!(preview.problems.len(), 1, "{:?}", preview.problems);
    assert!(preview.problems[0].contains("part of #99"));
    assert_eq!(preview.left_out.len(), 3, "{:?}", preview.left_out);
}

#[test]
fn parts_can_be_merged_in_any_order() {
    let part =
        |number: u64, of: u64| format!("fix: x (#{number})\n\n## Changelog\n\nPart of #{of}\n");
    let entry = "feat: x (#3)\n\n## Changelog\n\n- Added: One.\n".to_string();
    let repo = repo();
    for message in [part(1, 2), part(2, 3), entry, part(5, 6), part(6, 5)] {
        commit(&repo, &message);
    }
    let preview = next(&repo);
    assert_eq!(body(&preview), "### Added\n\n- One. (#3, #1, #2)\n");
    // These two only name each other.
    assert_eq!(preview.left_out.len(), 2, "{:?}", preview.left_out);
}

#[test]
fn a_revert_removes_what_no_release_had() {
    let repo = repo();
    let entry = "## Changelog\n\n- Added: One.\n";
    let first = commit(&repo, &format!("feat: a (#1)\n\n{entry}"));
    commit(
        &repo,
        "Revert \"feat: a (#1)\" (#2)\n\nReverts jdx/example#1",
    );
    commit(&repo, "feat: b (#3)");
    let revert = commit(
        &repo,
        &format!("Revert \"feat: b\"\n\nThis reverts commit {first}."),
    );
    let empty = next(&repo);
    assert_eq!(body(&empty), "### Added\n\n- B (#3)\n");

    // Taking a revert back brings the change back.
    commit(&repo, "feat: c (#4)");
    commit(&repo, "Revert \"feat: c\" (#5)\n\nReverts #4");
    commit(&repo, "Revert \"Revert \"feat: c\"\" (#6)\n\nReverts #5");
    assert_eq!(body(&next(&repo)), "### Added\n\n- C (#4)\n- B (#3)\n");

    repo.tag("v1.1.0");
    commit(
        &repo,
        "Revert \"feat: c\" (#7)\n\nReverts #4\n\n## Changelog\n\n- Changed: C is gone.\n",
    );
    commit(
        &repo,
        &format!("Revert \"x\" (#8)\n\nThis reverts commit {revert}."),
    );
    let preview = next(&repo);
    assert_eq!(
        body(&preview),
        "### Changed\n\n- Revert \"x\" (#8)\n- C is gone. (#7)\n"
    );
    assert_eq!(preview.problems.len(), 1);
    assert!(preview.problems[0].contains("#8 reverts a change that may be released"));
}

#[test]
fn git_itself_can_revert_a_revert() {
    let repo = repo();
    commit(&repo, "feat: a (#1)\n\n## Changelog\n\n- Added: One.\n");
    git(&repo, &["revert", "--no-edit", "HEAD"]);
    assert_eq!(body(&next(&repo)), "_No changes that users notice._\n");
    // Newer versions of git call this one `Reapply`.
    git(&repo, &["revert", "--no-edit", "HEAD"]);
    assert_eq!(body(&next(&repo)), "### Added\n\n- One. (#1)\n");

    let sha = crate::git::verify_ref(repo.path(), "HEAD").unwrap();
    commit(
        &repo,
        &format!("Revert \"x\" (#2)\n\nThis reverts commit {sha}."),
    );
    let sha = crate::git::verify_ref(repo.path(), "HEAD").unwrap();
    commit(
        &repo,
        &format!("Reapply \"feat: a (#1)\" (#3)\n\nThis reverts commit {sha}."),
    );
    commit(&repo, "Reapply \"dark\" theme on restart (#4)");
    assert_eq!(
        body(&next(&repo)),
        "### Added\n\n- One. (#1)\n\n\
         ### Changed\n\n- Reapply \"dark\" theme on restart (#4)\n"
    );
}

#[test]
fn a_merge_speaks_for_its_commits_only_with_a_section() {
    let repo = repo();
    git(&repo, &["branch", "-M", "main"]);
    let merge = |branch: &str, message: &str, commits: &[&str]| {
        git(&repo, &["switch", "-c", branch]);
        for message in commits {
            commit(&repo, message);
        }
        git(&repo, &["switch", "main"]);
        git(&repo, &["merge", "--no-ff", "-m", message, branch]);
    };
    merge(
        "a",
        "Merge pull request #1 from x/a\n\nfeat: a\n\n## Changelog\n\n- Added: One.\n",
        &[
            "feat: first try",
            "fix: own\n\n## Changelog\n\n- Fixed: Own.\n",
        ],
    );
    merge(
        "b",
        "Merge pull request #2 from x/b\n\nfeat: b",
        &["feat: second"],
    );
    let preview = next(&repo);
    let text = body(&preview);
    assert!(text.contains("- One. (#1)\n"), "{text}");
    assert!(text.contains("- Second ("), "{text}");
    assert!(text.contains("- Own. ("), "{text}");
    assert_eq!(preview.entries.len(), 3, "{text}");
    assert!(
        reasons(&preview).contains(&"feat: first try: #1 describes it".into()),
        "{:?}",
        preview.left_out
    );

    // Reverting a merge undoes everything that it brought in.
    let sha = |name: &str| crate::git::verify_ref(repo.path(), name).unwrap();
    let (second, first) = (sha("HEAD"), sha("HEAD^1"));
    commit(
        &repo,
        &format!(
            "Revert \"b\" (#3)\n\nThis reverts commit {second}, reversing\nchanges made to {first}."
        ),
    );
    let text = body(&next(&repo));
    assert!(!text.contains("Second") && text.contains("One."), "{text}");
    commit(&repo, "Revert \"a\" (#4)\n\nReverts #1");
    assert_eq!(body(&next(&repo)), "_No changes that users notice._\n");
}

#[test]
fn a_described_revert_still_undoes_its_change() {
    let repo = repo();
    git(&repo, &["branch", "-M", "main"]);
    let sha = commit(&repo, "feat: a (#1)");
    git(&repo, &["switch", "-c", "topic"]);
    commit(
        &repo,
        &format!("Revert \"feat: a\"\n\nThis reverts commit {sha}."),
    );
    commit(&repo, "feat: b");
    git(&repo, &["switch", "main"]);
    let message = "Merge pull request #2 from x/topic\n\n## Changelog\n\n- Added: B.\n";
    git(&repo, &["merge", "--no-ff", "-m", message, "topic"]);
    let preview = next(&repo);
    assert_eq!(body(&preview), "### Added\n\n- B. (#2)\n");
    assert!(preview.problems.is_empty(), "{:?}", preview.problems);
}

#[test]
fn reverting_a_merge_of_released_commits_is_listed() {
    let repo = repo();
    git(&repo, &["branch", "-M", "main"]);
    git(&repo, &["switch", "-c", "release"]);
    commit(&repo, "feat: a");
    repo.tag("v1.1.0");
    git(&repo, &["switch", "main"]);
    commit(&repo, "feat: b (#1)");
    git(
        &repo,
        &["merge", "--no-ff", "-m", "Merge release", "release"],
    );
    let sha = crate::git::verify_ref(repo.path(), "HEAD").unwrap();
    let message = format!("Revert \"Merge release\" (#2)\n\nThis reverts commit {sha}.");
    commit(&repo, &message);
    let preview = next(&repo);
    assert_eq!(preview.from.as_deref(), Some("v1.1.0"));
    let text = body(&preview);
    assert!(text.contains("- Revert \"Merge release\" (#2)"), "{text}");
    assert_eq!(preview.problems.len(), 1, "{:?}", preview.problems);
}

#[test]
fn a_reverted_merge_keeps_the_parent_that_git_names() {
    for (kept, expected) in [("HEAD^1", "Main"), ("HEAD^2", "Branch")] {
        let repo = repo();
        git(&repo, &["branch", "-M", "main"]);
        git(&repo, &["switch", "-c", "other"]);
        commit(&repo, "feat: branch (#1)");
        git(&repo, &["switch", "main"]);
        commit(&repo, "feat: main work (#2)");
        git(&repo, &["merge", "--no-ff", "-m", "Merge other", "other"]);
        let sha = |name: &str| crate::git::verify_ref(repo.path(), name).unwrap();
        let message = format!(
            "Revert \"Merge other\"\n\nThis reverts commit {}, reversing\nchanges made to {}.",
            sha("HEAD"),
            sha(kept)
        );
        commit(&repo, &message);
        let preview = next(&repo);
        let text = body(&preview);
        assert_eq!(preview.entries.len(), 1, "{text}");
        assert!(text.contains(expected), "{text}");
    }
}

#[test]
fn removals_are_due_when_a_release_reached_them() {
    let repo = repo();
    let deprecated = |number: u64, removal: &str| {
        commit(
            &repo,
            &format!(
                "feat: x (#{number})\n\n## Changelog\n\n\
                 - Deprecated: Old {number}.\nUpgrade: y\n  Removal: {removal}\n"
            ),
        );
    };
    for (number, removal) in [
        (1, "2.0"),
        (2, "2.0.0"),
        (3, "2.0.1"),
        (4, "2000-01-01"),
        (5, "2999-01-01"),
        (6, "1.10.0"),
        (9, "2.0.0-beta.1"),
        (10, "2.1.0-1.2"),
    ] {
        deprecated(number, removal);
    }
    repo.tag("v1.9.0");
    let due = |repo| {
        let mut due: Vec<u64> = next(repo).removals_due.iter().map(|r| r.change).collect();
        due.sort();
        due
    };
    assert_eq!(due(&repo), [4]);
    commit(&repo, "feat!: x (#7)");
    repo.tag("v2.0.0");
    assert_eq!(due(&repo), [1, 2, 4, 6, 9]);
    // The bullet can be indented, as the parser allows.
    commit(
        &repo,
        "feat: x (#11)\n\n## Changelog\n\n  - Removed #1: Gone.\n",
    );
    assert_eq!(due(&repo), [2, 4, 6, 9]);
    commit(&repo, "Revert \"feat: x\" (#12)\n\nReverts #11");
    assert_eq!(due(&repo), [1, 2, 4, 6, 9]);
    // A change that is left out for another reason isn't undone.
    commit(
        &repo,
        "feat: x (#13)\n\n## Changelog\n\n- Removed #1: Gone.\n- Part of #99\n",
    );
    assert_eq!(due(&repo), [2, 4, 6, 9]);
    commit(&repo, "Revert \"feat: x\" (#14)\n\nReverts #13");
    commit(
        &repo,
        "feat: x (#8)\n\n## Changelog\n\n- Removed #2: Gone.\n",
    );
    assert_eq!(due(&repo), [1, 4, 6, 9]);
    assert_eq!(
        body(&next(&repo)),
        "### Before you upgrade\n\n- **Removed:** Gone. (#8)\n"
    );

    // A release changes nothing about what was undone before it, or later.
    commit(
        &repo,
        "feat: x (#15)\n\n## Changelog\n\n- Removed #6: Gone.\n",
    );
    commit(&repo, "Revert \"feat: x\" (#16)\n\nReverts #15");
    assert_eq!(due(&repo), [1, 4, 6, 9]);
    repo.tag("v2.1.0");
    assert_eq!(due(&repo), [1, 3, 4, 6, 9, 10]);
    commit(&repo, "Revert \"feat: x\" (#17)\n\nReverts #8");
    commit(&repo, "Revert \"feat: x\" (#18)\n\nReverts #4");
    assert_eq!(due(&repo), [1, 2, 3, 6, 9, 10]);

    // Another name of the same commit leads to the same reminders.
    git(&repo, &["branch", "local", "v2.1.0"]);
    let named = preview(repo.path(), None, Some("local")).unwrap();
    assert_eq!(named.from.as_deref(), Some("v2.1.0"));
    assert_eq!(named.removals_due.len(), 6);
}

#[test]
fn an_old_release_is_compared_with_the_one_before() {
    let repo = repo();
    commit(&repo, "feat: a (#1)");
    repo.tag("cli/v3.0.0");
    commit(&repo, "feat: b (#2)");
    repo.tag("v1.9.0");
    repo.tag("v1");
    commit(&repo, "feat: c (#3)");
    repo.tag("v1.10.0-beta.1");
    commit(&repo, "feat: d (#4)");
    repo.tag("v1.10.0");
    commit(&repo, "feat: e (#5)");
    repo.tag("cli/v3.1.0");

    let github = Repo::github("jdx/example");
    let show = |to: Option<&str>, from: Option<&str>| {
        let preview = preview(repo.path(), to, from).unwrap();
        let changes: Vec<u64> = preview.entries.iter().map(|e| e.changes[0]).collect();
        let heading = preview.markdown(Some(&github));
        let heading = heading.lines().next().unwrap().to_string();
        (heading, changes, preview.date)
    };
    let compare = "https://github.com/jdx/example/compare";
    let (heading, changes, date) = show(Some("v1.10.0"), None);
    let date = date.unwrap();
    assert_eq!(
        heading,
        format!("## [1.10.0]({compare}/v1.9.0...v1.10.0) - {date}")
    );
    assert_eq!(changes, [4, 3]);
    let (heading, changes, _) = show(Some("cli/v3.1.0"), None);
    assert!(heading.contains("## [3.1.0]("), "{heading}");
    assert!(heading.contains("/cli/v3.0.0...cli/v3.1.0)"), "{heading}");
    assert_eq!(changes, [5, 4, 3, 2]);
    let (heading, changes, date) = show(None, None);
    assert_eq!(
        heading,
        format!("## [Unreleased]({compare}/v1.10.0...HEAD)")
    );
    assert_eq!((changes, date), (vec![5], None));
    // This isn't a tag, only a commit near one.
    assert!(
        show(Some("v1.10.0~1"), None)
            .0
            .starts_with("## [Unreleased]")
    );
    // The first release has nothing to compare with.
    assert_eq!(show(Some("v1.0.0"), None).0.matches("compare").count(), 0);

    // GitHub doesn't know local names.
    git(&repo, &["branch", "local", "v1.9.0"]);
    let commit = crate::git::verify_ref(repo.path(), "v1.9.0").unwrap();
    let (heading, changes, _) = show(Some("local"), Some("cli/v3.0.0"));
    assert_eq!(
        heading,
        format!("## [Unreleased]({compare}/cli/v3.0.0...{commit})")
    );
    assert_eq!(changes, [2]);
    let (heading, ..) = show(None, Some("local"));
    assert!(heading.contains("/v1.9.0...HEAD"), "{heading}");
    let commit = crate::git::verify_ref(repo.path(), "v1.10.0~1").unwrap();
    let (heading, ..) = show(None, Some("v1.10.0~1"));
    assert!(heading.contains(&format!("/{commit}...HEAD")), "{heading}");
}

#[test]
fn the_last_release_has_to_be_clear() {
    let repo = TempRepo::new();
    commit(&repo, "feat: a (#1)");
    assert_eq!(next(&repo).from, None);
    assert_eq!(next(&repo).entries.len(), 1);
    repo.tag("cli/v1.0.0");
    commit(&repo, "feat: b (#2)");
    assert_eq!(next(&repo).from.as_deref(), Some("cli/v1.0.0"));
    repo.tag("web/v1.0.0");
    let error = preview(repo.path(), None, None).unwrap_err().to_string();
    assert!(error.contains("--from"), "{error}");
}

#[test]
fn the_highest_version_is_the_last_release() {
    let repo = repo();
    commit(&repo, "feat: a (#1)");
    repo.tag("1.9.0");
    commit(&repo, "feat: b (#2)");
    repo.tag("1.10.0");
    commit(&repo, "feat: c (#3)");
    assert_eq!(next(&repo).from.as_deref(), Some("1.10.0"));
    let old = preview(repo.path(), Some("1.10.0"), None).unwrap();
    assert_eq!(old.from.as_deref(), Some("1.9.0"));
}

#[test]
fn links_follow_the_forge() {
    let repo = repo();
    commit(&repo, "feat: a\n\nSee merge request group/example!12");
    let sha = commit(&repo, "feat: b");
    let text = next(&repo).markdown(Some(&Repo::gitlab("group/example", "https://gitlab.com")));
    let web = "https://gitlab.com/group/example/-";
    for part in [
        format!("({web}/compare/v1.0.0...HEAD)"),
        format!("([!12]({web}/merge_requests/12))"),
        format!("([{}]({web}/commit/{sha}))", &sha[..7]),
    ] {
        assert!(text.contains(&part), "expected {part} in {text}");
    }
}

#[test]
fn notes_say_what_the_changelog_does_not() {
    let repo = repo();
    commit(&repo, "feat: a (#1)");
    commit(&repo, "docs: b (#2)");
    let preview = next(&repo);
    let short = preview.notes(false).join("\n");
    assert!(short.contains("1 of 1 entries are only titles"), "{short}");
    assert!(short.contains("--explain"), "{short}");
    let long = preview.notes(true).join("\n");
    assert!(
        long.contains("left out: #2 docs: b (users normally"),
        "{long}"
    );

    let json = serde_json::to_value(&preview).unwrap();
    assert_eq!(json["from"], "v1.0.0");
    assert_eq!(json["entries"][0]["kind"], "added");
    assert_eq!(json["entries"][0]["changes"], serde_json::json!([1]));
    assert_eq!(json["left_out"][0]["change"], 2);
}

#[test]
fn titles_keep_their_code() {
    for (title, expected) in [
        ("handle a*b and <c>", "Handle a\\*b and \\<c>"),
        ("handle `a*b` and *", "Handle `a*b` and \\*"),
        ("handle ``a*`b`` and *", "Handle ``a*`b`` and \\*"),
        ("handle ``a*b` and *", "Handle ``a\\*b` and \\*"),
        ("handle ` é*", "Handle ` é\\*"),
        ("`x` works", "`x` works"),
        ("élan", "Élan"),
        ("", ""),
    ] {
        assert_eq!(sentence(title), expected);
    }
}
