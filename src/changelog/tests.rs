use super::*;
use crate::test_helpers::TempRepo;

const FIXED: &str = "## Changelog\n\n- Fixed: x\n";
const BREAKING: &str = "## Changelog\n\n- Breaking: x\n  Upgrade: y\n";

fn run(repo: &TempRepo, title: &str, description: &str) -> Report {
    check(
        repo.path(),
        &Change {
            number: Some(99),
            title: Some(title.into()),
            description: description.into(),
            range: None,
        },
    )
    .unwrap()
}

fn assert_report(report: &Report, status: Status, expected: &str) {
    let text = serde_json::to_string_pretty(report).unwrap();
    assert_eq!(report.status, status, "{text}");
    assert!(text.contains(expected), "expected {expected} in {text}");
}

fn repo() -> TempRepo {
    let repo = TempRepo::new();
    repo.write_file("a", "0");
    repo.commit("chore: start");
    repo
}

#[test]
fn the_type_decides_whether_an_entry_is_needed() {
    let repo = repo();
    for title in [
        "feat: x",
        "fix(cli): x",
        "perf: x",
        "security: x",
        "Update x",
    ] {
        let report = run(&repo, title, "Text.");
        assert_report(&report, Status::Failed, "has no `## Changelog` section");
        assert!(report.problems[0].help.unwrap().contains("- Fixed: "));
        assert_eq!(run(&repo, title, FIXED).status, Status::Ok, "{title}");
        let none = run(&repo, title, "## Changelog\n\nNone\n");
        assert_report(&none, Status::Ok, "don't notice");
    }
    for title in ["chore: x", "docs(api): x", "ci: x", "refactor: x"] {
        assert_eq!(run(&repo, title, "Text.").status, Status::Ok, "{title}");
        assert_eq!(run(&repo, title, FIXED).entries.len(), 1, "{title}");
        let wrong = run(&repo, title, "## Changelog\n\n- Foo: x");
        assert_eq!(wrong.status, Status::Failed, "{title}");
    }
}

#[test]
fn the_example_for_a_missing_section_is_valid() {
    let example = entry::tests::examples(EXAMPLE);
    assert_eq!(example.len(), 1);
    assert_eq!(run(&repo(), "fix: x", &example[0]).status, Status::Ok);
}

#[test]
fn a_breaking_entry_and_the_title_belong_together() {
    let repo = repo();
    let experimental = "## Changelog\n\n- Breaking (experimental): x\n  Upgrade: y\n";
    assert_eq!(run(&repo, "feat!: x", BREAKING).status, Status::Ok);
    assert_eq!(run(&repo, "fix: x", experimental).status, Status::Ok);
    assert_report(
        &run(&repo, "feat: x", BREAKING),
        Status::Failed,
        "the title has no `!`",
    );
    for (title, body) in [
        ("feat!: x", FIXED),
        ("feat(a)!: x", experimental),
        ("chore!: x", ""),
        ("fix!: x", "## Changelog\n\nNone\n"),
    ] {
        assert_report(
            &run(&repo, title, body),
            Status::Failed,
            "The title has a `!`",
        );
    }
}

#[test]
fn part_of_needs_an_unreleased_pull_request() {
    let repo = repo();
    repo.write_file("a", "1");
    repo.commit("feat: old (#1)");
    repo.tag("v1.0.0");
    repo.write_file("a", "2");
    repo.commit("Revert \"feat: old (#1)\" (#2)");
    repo.tag("v1.1.0-beta.1");
    repo.tag("v1.1.0-1.2");
    repo.tag("v1");
    for number in [2, 3] {
        let report = run(
            &repo,
            "fix: x",
            &format!("## Changelog\n\nPart of #{number}\n"),
        );
        assert_report(&report, Status::Ok, "isn't released yet");
        assert_eq!(report.part_of, [number]);
    }
    assert_report(
        &run(&repo, "fix: x", "## Changelog\n\nPart of #1\n"),
        Status::Failed,
        "#1 is already released",
    );
    assert_report(
        &run(&repo, "fix: x", "## Changelog\n\nPart of #99\n"),
        Status::Failed,
        "names this pull request itself",
    );
}

#[test]
fn a_removal_needs_a_released_announcement() {
    let repo = repo();
    let deprecated = "## Changelog\n\n- Deprecated: x\nUpgrade: y\nRemoval: 2.0.0";
    repo.write_file("a", "1");
    repo.commit(&format!("feat: announce (#1)\n\n{deprecated}\n"));
    repo.write_file("a", "2");
    repo.commit("feat: something else (#2)\n\n## Changelog\n\n- Added: x\n");
    repo.tag("v1.0.0");
    repo.write_file("a", "3");
    repo.commit(&format!("feat: too late (#3)\n\n{deprecated}\n"));
    let removed = |n| {
        run(
            &repo,
            "feat: x",
            &format!("## Changelog\n\n- Removed #{n}: x\n"),
        )
    };
    assert_eq!(removed(1).status, Status::Ok);
    assert_report(&removed(2), Status::Failed, "has no `Deprecated` entry");
    assert_report(&removed(3), Status::Failed, "no release contains #3");
}

#[test]
fn a_revert_needs_an_entry_only_after_a_release() {
    let repo = repo();
    repo.write_file("a", "1");
    repo.commit("feat: old (#1)");
    repo.tag("cli/v1.0.0");
    let released = crate::git::verify_ref(repo.path(), "HEAD").unwrap();
    repo.write_file("a", "2");
    repo.commit("feat: new (#2)");
    let unreleased = crate::git::verify_ref(repo.path(), "HEAD").unwrap();
    let title = "Revert \"feat: something\"";
    for body in [
        "Reverts jdx/example#2".to_string(),
        format!("This reverts commit {unreleased}."),
    ] {
        assert_report(&run(&repo, title, &body), Status::Ok, "never released");
        let reapply = "Reapply \"feat: something\"";
        assert_report(&run(&repo, reapply, &body), Status::Ok, "never released");
    }
    for body in [
        "Reverts jdx/example#1".to_string(),
        format!("This reverts commit {released}."),
    ] {
        assert_report(
            &run(&repo, "revert: something", &body),
            Status::Failed,
            "already released",
        );
    }
    assert_report(
        &run(&repo, title, "Because."),
        Status::Failed,
        "isn't clear",
    );
}

#[test]
fn dependency_updates_need_no_entry() {
    let repo = repo();
    let base = crate::git::verify_ref(repo.path(), "HEAD").unwrap();
    let range = |to: &str| Some((base.clone(), to.to_string()));
    repo.write_file("Cargo.lock", "1");
    repo.write_file("crates/a/Cargo.toml", "1");
    repo.commit("fix(deps): update");
    let update = crate::git::verify_ref(repo.path(), "HEAD").unwrap();
    repo.write_file("src/lib.rs", "1");
    repo.commit("more");
    let check = |title: &str, description: &str, range| {
        check(
            repo.path(),
            &Change {
                number: Some(1),
                title: Some(title.into()),
                description: description.into(),
                range,
            },
        )
        .unwrap()
    };
    let report = check("fix(deps): update pklr to 7.1", "", range(&update));
    assert_report(&report, Status::Ok, "only dependencies");
    assert!(report.problems.is_empty());
    assert_report(
        &check("fix(deps): update pklr to v8", "", range(&update)),
        Status::Ok,
        "major update",
    );
    // Release notes of the dependency.
    assert_report(
        &check(
            "fix(deps): update x",
            "## Changelog\n\nMany things.",
            range(&update),
        ),
        Status::Ok,
        "\"level\": \"warning\"",
    );
    assert_report(
        &check(
            "fix(deps): update x (RUSTSEC-2026-0001)",
            "",
            range(&update),
        ),
        Status::Failed,
        "has no `## Changelog` section",
    );
    for section in ["## Changelog\n", "## Changelog\n\n- Foo: x"] {
        let title = "fix(deps): update x (CVE-2026-1234)";
        let report = check(title, section, range(&update));
        assert_report(&report, Status::Failed, "\"level\": \"error\"");
    }
    assert_report(
        &check("chore(deps): update x (CVE-2026-1234)", "", range(&update)),
        Status::Failed,
        "names a security advisory",
    );
    assert_report(
        &check("chore(deps): update x", "", range(&update)),
        Status::Ok,
        "type `chore`",
    );
    for section in ["", "## Changelog\n\n- Foo: x"] {
        let report = check("fix(deps)!: update x", section, range(&update));
        assert_report(&report, Status::Failed, "\"level\": \"error\"");
    }
    // mise has a feature with this scope.
    assert_report(
        &check("fix(deps): say when a date is missing", "", range("HEAD")),
        Status::Failed,
        "has no `## Changelog` section",
    );
}

#[test]
fn warns_about_signs_of_a_breaking_change() {
    let repo = repo();
    let sign = "It now fails without a config.\n\n";
    let report = run(&repo, "fix: x", &format!("{sign}{FIXED}"));
    assert_report(&report, Status::Ok, "now fails");
    assert_eq!(report.problems[0].level, Level::Warning);
    for body in [
        format!("{sign}## Changelog\n\n- Changed: x\n  Upgrade: y\n"),
        format!("This is not a breaking change.\n\n{FIXED}"),
        format!("```\n{sign}```\n\n{FIXED}"),
    ] {
        let report = run(&repo, "fix: x", &body);
        assert!(report.problems.is_empty(), "{body}\n{:?}", report.problems);
    }
}

#[test]
fn reads_the_pull_request_of_an_event() {
    let change = Change::from_event(
        r#"{"action":"edited","pull_request":{"number":7,"title":"fix: x","body":null,"base":{"sha":"a","ref":"main"},"head":{"sha":"b"}}}"#,
    )
    .unwrap()
    .unwrap();
    assert_eq!(change.number, Some(7));
    assert_eq!(change.description, "");
    assert_eq!(change.range, Some(("a".into(), "b".into())));
    assert!(
        Change::from_event(r#"{"merge_group":{}}"#)
            .unwrap()
            .is_none()
    );
}

#[test]
fn a_shallow_clone_is_an_error() {
    let repo = repo();
    repo.write_file("a", "1");
    repo.commit("feat: y (#1)");
    let clone = tempfile::tempdir().unwrap();
    let status = std::process::Command::new("git")
        .args(["clone", "-q", "--depth", "1"])
        .arg(format!("file://{}", repo.path().display()))
        .arg(clone.path())
        .status()
        .unwrap();
    assert!(status.success());
    let change = Change {
        title: Some("fix: x".into()),
        description: "## Changelog\n\nPart of #1\n".into(),
        ..Default::default()
    };
    let error = check(clone.path(), &change).unwrap_err().to_string();
    assert!(error.contains("fetch-depth: 0"), "{error}");
}

#[test]
fn the_guide_has_no_metadata() {
    assert!(guide().starts_with("# Pull request descriptions"));
}

#[test]
fn entries_after_an_unindented_code_block_are_not_lost() {
    let code = |indent: &str| {
        format!(
            "## Changelog\n\n- Changed: x\n  Upgrade: y\n\n{indent}```sh\n{indent}z\n{indent}```\n\n\
             - Added: w\n"
        )
    };
    let repo = repo();
    assert_report(
        &run(&repo, "feat: x", &code("")),
        Status::Failed,
        "This entry isn't read",
    );
    assert_eq!(run(&repo, "feat: x", &code("  ")).entries.len(), 2);
}
