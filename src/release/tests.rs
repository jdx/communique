use std::path::Path;
use std::process::Command;

use serde_json::{Value, json};
use wiremock::matchers::{body_partial_json, method, path, path_regex, query_param};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

use super::*;

const BUMP: &str = r#"printf 1.1.0 > version.txt
printf 1.1.0 > "$COMMUNIQUE_VERSION_FILE"
printf 'Some notes' > "$COMMUNIQUE_NOTES_FILE"
echo noise"#;

fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_string()
}

/// A bare remote, a clone of it, and GitHub's API.
struct Fixture {
    dir: tempfile::TempDir,
    server: MockServer,
    config: ReleaseConfig,
}

impl Fixture {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        git(
            dir.path(),
            &["init", "-q", "--bare", "-b", "main", "origin"],
        );
        git(dir.path(), &["clone", "-q", "origin", "work"]);
        let server = MockServer::start().await;
        let fixture = Self {
            dir,
            server,
            config: ReleaseConfig {
                checks: Some(vec!["test".into()]),
                ..Default::default()
            },
        };
        let work = fixture.work();
        git(&work, &["checkout", "-q", "-B", "main"]);
        git(&work, &["config", "user.name", "Test"]);
        git(&work, &["config", "user.email", "test@example.com"]);
        git(&work, &["config", "commit.gpgsign", "false"]);
        fixture.merge("version.txt", "1.0.0");
        git(&work, &["tag", "v1.0.0"]);
        git(&work, &["push", "-q", "origin", "v1.0.0"]);

        // Defaults that a test can override with a higher priority.
        fixture
            .get("/repos/o/r", json!({"default_branch": "main"}))
            .await;
        fixture.get("/repos/o/r/pulls", json!([])).await;
        fixture
            .get(
                "/repos/o/r/rules/branches/main",
                json!([{"type": "required_status_checks", "parameters": {
                    "required_status_checks": [{"context": "test", "integration_id": 1}]}}]),
            )
            .await;
        fixture
            .get("/repos/o/r/branches/main", json!({"name": "main"}))
            .await;
        Mock::given(path_regex("/commits/[0-9a-f]+/check-runs$"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"check_runs": []})))
            .with_priority(9)
            .mount(&fixture.server)
            .await;
        Mock::given(path_regex("/commits/[0-9a-f]+/status$"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"statuses": []})))
            .with_priority(9)
            .mount(&fixture.server)
            .await;
        fixture
    }

    async fn get(&self, at: &str, body: Value) {
        Mock::given(method("GET"))
            .and(path(at))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .with_priority(9)
            .mount(&self.server)
            .await;
    }

    async fn check(&self, sha: &str, conclusion: Option<&str>) {
        Mock::given(path(format!("/repos/o/r/commits/{sha}/check-runs")))
            .and(query_param("check_name", "test"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"check_runs": [{"conclusion": conclusion}]})),
            )
            .mount(&self.server)
            .await;
    }

    async fn open_pr(&self, branch: &str, sha: &str) {
        self.pr(branch, sha, "o/r").await;
    }

    async fn pr(&self, branch: &str, sha: &str, repo: &str) {
        Mock::given(method("GET"))
            .and(path("/repos/o/r/pulls"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([{
                "number": 7, "html_url": "https://github.com/o/r/pull/7", "state": "open",
                "merged_at": null, "merge_commit_sha": null,
                "head": {"ref": branch, "sha": sha, "repo": {"full_name": repo}}}])))
            .with_priority(1)
            .mount(&self.server)
            .await;
    }

    async fn accept_new_pr(&self) {
        Mock::given(method("POST"))
            .and(path("/repos/o/r/pulls"))
            .respond_with(ResponseTemplate::new(201).set_body_json(json!({
                "number": 7, "html_url": "https://github.com/o/r/pull/7", "state": "open",
                "merged_at": null, "merge_commit_sha": null,
                "head": {"ref": "x", "sha": "x", "repo": {"full_name": "o/r"}}})))
            .expect(1)
            .mount(&self.server)
            .await;
    }

    fn work(&self) -> PathBuf {
        self.dir.path().join("work")
    }

    fn origin(&self) -> PathBuf {
        self.dir.path().join("origin")
    }

    /// Put a commit on the remote's main branch.
    fn merge(&self, file: &str, content: &str) -> String {
        let work = self.work();
        std::fs::write(work.join(file), content).unwrap();
        git(&work, &["add", "-A"]);
        git(
            &work,
            &["commit", "-q", "-m", &format!("feat: change {file}")],
        );
        git(&work, &["push", "-q", "origin", "main"]);
        git(&work, &["rev-parse", "HEAD"])
    }

    async fn context(&self) -> Context {
        let api = GitHubClient::with_base_url("t".into(), "o/r", self.server.uri()).unwrap();
        Context::new(self.config.clone(), api, self.work(), None)
            .await
            .unwrap()
    }

    async fn start(&self, command: &str) -> Result<Outcome> {
        self.start_with(StartOptions {
            version_command: Some(command.into()),
            ..Default::default()
        })
        .await
    }

    async fn start_with(&self, opts: StartOptions) -> Result<Outcome> {
        start(&self.context().await, &opts).await
    }

    async fn finish(&self) -> Result<Outcome> {
        finish(&self.context().await, &FinishOptions::default()).await
    }

    fn remote(&self, reference: &str) -> String {
        git(&self.origin(), &["rev-parse", reference])
    }

    fn remote_has(&self, reference: &str) -> bool {
        !git(&self.origin(), &["for-each-ref", reference]).is_empty()
    }

    /// Start 1.1.0, publish it, and show its pull request as open.
    async fn published(&self) -> String {
        let source = self.merge("a.txt", "a");
        self.check(&source, Some("success")).await;
        self.accept_new_pr().await;
        let release = self.start(BUMP).await.unwrap().commit.unwrap();
        git(&self.origin(), &["tag", "v1.1.0", &release]);
        self.open_pr("release/1.1.0", &release).await;
        release
    }
}

#[tokio::test]
async fn start_makes_one_commit_from_the_newest_commit_that_passed() {
    let mut f = Fixture::new().await;
    f.config.labels = vec!["release".into()];
    let passed = f.merge("a.txt", "a");
    let skipped = f.merge("b.txt", "b");
    let running = f.merge("c.txt", "c");
    f.merge("d.txt", "d"); // no check at all
    f.check(&passed, Some("success")).await;
    f.check(&skipped, Some("skipped")).await;
    f.check(&running, None).await;
    f.accept_new_pr().await;
    Mock::given(method("POST"))
        .and(path("/repos/o/r/issues/7/labels"))
        .and(body_partial_json(json!({"labels": ["release"]})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .expect(1)
        .mount(&f.server)
        .await;

    let before = git(&f.work(), &["for-each-ref", "refs/heads", "refs/tags"]);
    let outcome = f.start(BUMP).await.unwrap();

    assert_eq!(outcome.status, Status::Started);
    assert_eq!(outcome.source.as_deref(), Some(passed.as_str()));
    assert_eq!(outcome.tag.as_deref(), Some("v1.1.0"));
    let release = f.remote("refs/heads/release/1.1.0");
    assert_eq!(outcome.commit.as_deref(), Some(release.as_str()));
    let origin = f.origin();
    assert_eq!(
        git(&origin, &["log", "-1", "--format=%P", &release]),
        passed
    );
    assert_eq!(
        git(&origin, &["log", "-1", "--format=%B", &release]),
        format!("chore: release 1.1.0\n\nRelease-source: {passed}")
    );
    assert_eq!(
        git(&origin, &["show", &format!("{release}:version.txt")]),
        "1.1.0"
    );

    // The user's own checkout and references stay as they were.
    assert_eq!(git(&f.work(), &["status", "--porcelain"]), "");
    assert_eq!(
        git(&f.work(), &["for-each-ref", "refs/heads", "refs/tags"]),
        before
    );
    assert_eq!(git(&f.work(), &["worktree", "list"]).lines().count(), 1);

    let requests = f.server.received_requests().await.unwrap();
    let body: Value = requests
        .iter()
        .find(|r: &&Request| r.method.as_str() == "POST" && r.url.path().ends_with("/pulls"))
        .unwrap()
        .body_json()
        .unwrap();
    assert_eq!(body["head"], "release/1.1.0");
    assert_eq!(body["base"], "main");
    let text = body["body"].as_str().unwrap();
    assert!(text.starts_with("Some notes"), "{text}");
    assert!(text.contains(&passed), "{text}");
}

#[tokio::test]
async fn a_dry_run_pushes_nothing() {
    let f = Fixture::new().await;
    let source = f.merge("a.txt", "a");
    f.check(&source, Some("success")).await;
    let outcome = f
        .start_with(StartOptions {
            version_command: Some(BUMP.into()),
            dry_run: true,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(outcome.status, Status::DryRun);
    assert!(outcome.message.contains("version.txt"));
    assert!(!f.remote_has("refs/heads/release/"));
}

#[tokio::test]
async fn start_again_leaves_a_running_release_alone() {
    let f = Fixture::new().await;
    let source = f.merge("a.txt", "a");
    f.check(&source, Some("success")).await;
    f.accept_new_pr().await;
    let release = f.start(BUMP).await.unwrap().commit.unwrap();
    f.open_pr("release/1.1.0", &release).await;
    let newer = f.merge("b.txt", "b");
    f.check(&newer, Some("success")).await;

    let outcome = f.start("exit 1").await.unwrap();
    assert_eq!(outcome.status, Status::Exists);
    assert_eq!(outcome.source.as_deref(), Some(source.as_str()));
    assert_eq!(f.remote("refs/heads/release/1.1.0"), release);
}

#[tokio::test]
async fn start_replaces_a_failed_release_once_a_newer_commit_passed() {
    let f = Fixture::new().await;
    let source = f.merge("a.txt", "a");
    f.check(&source, Some("success")).await;
    f.accept_new_pr().await;
    let release = f.start(BUMP).await.unwrap().commit.unwrap();
    f.open_pr("release/1.1.0", &release).await;
    f.check(&release, Some("failure")).await;

    let outcome = f.start(BUMP).await.unwrap();
    assert_eq!(outcome.status, Status::Exists);
    assert!(outcome.message.contains("no newer commit"));

    let fix = f.merge("b.txt", "fixed");
    f.check(&fix, Some("success")).await;
    Mock::given(method("PATCH"))
        .and(path("/repos/o/r/pulls/7"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .expect(1)
        .mount(&f.server)
        .await;
    let outcome = f.start(BUMP).await.unwrap();
    assert_eq!(outcome.status, Status::Replaced);
    assert_eq!(outcome.source.as_deref(), Some(fix.as_str()));
    let replaced = f.remote("refs/heads/release/1.1.0");
    assert_eq!(
        git(&f.origin(), &["log", "-1", "--format=%P", &replaced]),
        fix
    );

    // Another version can't take over the open pull request.
    let err = f
        .start_with(StartOptions {
            version_command: Some(BUMP.replace("1.1.0", "2.0.0")),
            replace: true,
            ..Default::default()
        })
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("release 1.1.0 is still open"), "{err}");
}

#[tokio::test]
async fn start_never_replaces_a_release_with_an_older_one() {
    let f = Fixture::new().await;
    let older = f.merge("a.txt", "a");
    let source = f.merge("b.txt", "b");
    f.check(&source, Some("success")).await;
    f.accept_new_pr().await;
    let release = f.start(BUMP).await.unwrap().commit.unwrap();

    // Somebody repeats the checks of the source, and they fail this time.
    f.server.reset().await;
    f.get("/repos/o/r", json!({"default_branch": "main"})).await;
    f.get("/repos/o/r/rules/branches/main", json!([])).await;
    f.get("/repos/o/r/branches/main", json!({})).await;
    Mock::given(path_regex("/status$"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"statuses": []})))
        .mount(&f.server)
        .await;
    f.open_pr("release/1.1.0", &release).await;
    f.check(&older, Some("success")).await;
    f.check(&source, Some("failure")).await;
    // Only `checks` in the configuration names this one, no rule does.
    f.check(&release, Some("failure")).await;
    let err = f.start(BUMP).await.unwrap_err().to_string();
    assert!(err.contains("made from the newer"), "{err}");
    assert_eq!(f.remote("refs/heads/release/1.1.0"), release);
}

#[tokio::test]
async fn the_version_command_sees_new_tags_and_no_hook_changes_the_commit() {
    let f = Fixture::new().await;
    let source = f.merge("a.txt", "a");
    f.check(&source, Some("success")).await;
    f.accept_new_pr().await;
    git(&f.origin(), &["tag", "other-v5", &source]);
    let hook = f.work().join(".git/hooks/prepare-commit-msg");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(&hook, "#!/bin/sh\necho replaced > \"$1\"\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let command = format!("git rev-parse --verify -q refs/tags/other-v5 || exit 1; {BUMP}");
    let outcome = f.start(&command).await.unwrap();
    assert_eq!(outcome.status, Status::Started);
    let message = git(
        &f.origin(),
        &["log", "-1", "--format=%s", "refs/heads/release/1.1.0"],
    );
    assert_eq!(message, "chore: release 1.1.0");
}

#[tokio::test]
async fn a_status_does_not_stand_in_for_a_check_of_an_app() {
    let f = Fixture::new().await;
    let sha = "a".repeat(40);
    Mock::given(path(format!("/repos/o/r/commits/{sha}/status")))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"statuses": [{"context": "test", "state": "success"}]})),
        )
        .mount(&f.server)
        .await;
    let api = f.context().await.api;
    let state = async |app| {
        let name = "test".to_string();
        api.check_state(&sha, &api::Check { name, app })
            .await
            .unwrap()
    };
    assert_eq!(state(None).await, api::CheckState::Passed);
    assert_eq!(state(Some(1)).await, api::CheckState::Missing);
}

#[tokio::test]
async fn start_finds_a_pull_request_whose_creation_seemed_to_fail() {
    let f = Fixture::new().await;
    let source = f.merge("a.txt", "a");
    f.check(&source, Some("success")).await;
    Mock::given(method("POST"))
        .and(path("/repos/o/r/pulls"))
        .respond_with(ResponseTemplate::new(422).set_body_json(json!({"message":
            "Validation Failed", "errors": [{"message": "A pull request already exists"}]})))
        .mount(&f.server)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/o/r/pulls"))
        .and(query_param("state", "all"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{
            "number": 7, "html_url": "https://github.com/o/r/pull/7", "state": "open",
            "merged_at": null, "merge_commit_sha": null,
            "head": {"ref": "release/1.1.0", "sha": "x", "repo": {"full_name": "o/r"}}}])))
        .with_priority(1)
        .mount(&f.server)
        .await;
    let outcome = f.start(BUMP).await.unwrap();
    assert!(outcome.pull_request.unwrap().ends_with("/7"));
}

#[tokio::test]
async fn start_refuses_while_a_published_release_is_not_merged_back() {
    let f = Fixture::new().await;
    f.published().await;
    let newer = f.merge("b.txt", "b");
    f.check(&newer, Some("success")).await;
    let err = f.start(BUMP).await.unwrap_err().to_string();
    assert!(err.contains("communique release finish 1.1.0"), "{err}");
}

/// Publish 1.1.0 from a second commit on its release branch.
async fn published_with_a_second_commit(f: &Fixture, message: &str) -> String {
    let source = f.merge("a.txt", "a");
    f.check(&source, Some("success")).await;
    f.accept_new_pr().await;
    let release = f.start(BUMP).await.unwrap().commit.unwrap();
    let work = f.work();
    git(&work, &["fetch", "-q", "origin"]);
    git(&work, &["switch", "-q", "release/1.1.0"]);
    std::fs::write(work.join("checksums.txt"), "abc").unwrap();
    git(&work, &["add", "-A"]);
    let message = message.replace("{release}", &release);
    git(&work, &["commit", "-q", "-m", &message]);
    git(&work, &["push", "-q", "origin", "release/1.1.0"]);
    let tagged = git(&work, &["rev-parse", "HEAD"]);
    git(&work, &["switch", "-q", "main"]);
    git(&f.origin(), &["tag", "v1.1.0", &tagged]);
    f.open_pr("release/1.1.0", &tagged).await;
    tagged
}

#[tokio::test]
async fn start_never_replaces_a_release_whose_crates_are_going_out() {
    const MARKER: &str = "refs/communique/publishing/1.1.0";
    let f = Fixture::new().await;
    let source = f.merge("a.txt", "a");
    f.check(&source, Some("success")).await;
    f.accept_new_pr().await;
    let release = f.start(BUMP).await.unwrap().commit.unwrap();
    let newer = f.merge("b.txt", "b");
    f.check(&newer, Some("success")).await;
    git(&f.origin(), &["update-ref", MARKER, &release]);
    let replace = || StartOptions {
        version_command: Some(BUMP.into()),
        replace: true,
        ..Default::default()
    };

    // Without its pull request, and then with it.
    for _ in 0..2 {
        for opts in [
            replace(),
            StartOptions {
                replace: false,
                ..replace()
            },
        ] {
            let err = f.start_with(opts).await.unwrap_err().to_string();
            assert!(err.contains("Repeat the run that publishes it"), "{err}");
            assert!(err.contains(MARKER), "{err}");
            assert!(!err.contains("--replace"), "{err}");
        }
        f.open_pr("release/1.1.0", &release).await;
    }
    assert_eq!(f.remote("refs/heads/release/1.1.0"), release);

    // Once somebody deletes it, the version is given up.
    git(&f.origin(), &["update-ref", "-d", MARKER]);
    let mut dry_run = replace();
    dry_run.dry_run = true;
    let outcome = f.start_with(dry_run).await.unwrap();
    assert!(outcome.message.contains("Would replace"));

    // It can also appear while the version command runs.
    let mut late = replace();
    late.version_command = Some(format!(
        "{BUMP}\ngit --git-dir='{}' update-ref {MARKER} {release}",
        f.origin().display()
    ));
    let err = f.start_with(late).await.unwrap_err().to_string();
    assert!(err.contains("Repeat the run that publishes it"), "{err}");
    assert_eq!(f.remote("refs/heads/release/1.1.0"), release);

    // With the tag, it is a release like any other.
    git(&f.origin(), &["tag", "v1.1.0", &release]);
    let err = f.start(BUMP).await.unwrap_err().to_string();
    assert!(err.contains("communique release finish 1.1.0"), "{err}");
}

#[tokio::test]
async fn start_replaces_a_release_that_has_a_later_commit() {
    let f = Fixture::new().await;
    let head =
        published_with_a_second_commit(&f, "chore: checksums\n\nRelease-source: {release}").await;
    git(&f.origin(), &["tag", "-d", "v1.1.0"]);
    let outcome = f.start(BUMP).await.unwrap();
    assert_eq!(outcome.status, Status::Exists);
    let source = git(&f.origin(), &["rev-parse", "main"]);
    assert_eq!(outcome.source, Some(source));
    assert_eq!(outcome.commit, None);

    let newer = f.merge("b.txt", "b");
    f.check(&newer, Some("success")).await;
    let outcome = f
        .start_with(StartOptions {
            version_command: Some(BUMP.into()),
            replace: true,
            dry_run: true,
        })
        .await
        .unwrap();
    assert!(outcome.message.contains("Would replace"));
    assert_eq!(outcome.source, Some(newer));
    assert_eq!(f.remote("refs/heads/release/1.1.0"), head);
}

#[tokio::test]
async fn an_unmerged_release_is_found_when_its_tag_is_on_a_later_commit() {
    for message in ["checksums", "checksums\n\nRelease-source: {release}"] {
        let f = Fixture::new().await;
        let tagged = published_with_a_second_commit(&f, message).await;
        let source = git(&f.origin(), &["rev-parse", &format!("{tagged}~2")]);
        git(&f.work(), &["config", "grep.patternType", "fixed"]);
        let newer = f.merge("b.txt", "b");
        f.check(&newer, Some("success")).await;

        let err = f.start(BUMP).await.unwrap_err().to_string();
        assert!(err.contains("communique release finish 1.1.0"), "{err}");

        for version in [None, Some("1.1.0".to_string())] {
            let opts = FinishOptions {
                version,
                dry_run: true,
                ..Default::default()
            };
            let outcome = finish(&f.context().await, &opts).await.unwrap();
            assert_eq!(outcome.status, Status::DryRun);
            assert_eq!(outcome.commit.as_deref(), Some(tagged.as_str()));
            assert_eq!(outcome.source.as_deref(), Some(source.as_str()));
        }

        // Naming it again after the merge is no error.
        let work = f.work();
        git(&work, &["merge", "-q", "--no-ff", "-m", "back", &tagged]);
        git(&work, &["push", "-q", "origin", "main"]);
        let opts = FinishOptions {
            version: Some("1.1.0".into()),
            ..Default::default()
        };
        let outcome = finish(&f.context().await, &opts).await.unwrap();
        assert_eq!(outcome.status, Status::AlreadyMerged);
        assert_eq!(outcome.source.as_deref(), Some(source.as_str()));
    }
}

#[tokio::test]
async fn naming_a_release_that_main_was_fast_forwarded_to_is_no_error() {
    let f = Fixture::new().await;
    let release = f.published().await;
    let work = f.work();
    git(&work, &["fetch", "-q", "origin"]);
    git(&work, &["merge", "-q", "--ff-only", &release]);
    git(&work, &["push", "-q", "origin", "main"]);
    let opts = FinishOptions {
        version: Some("1.1.0".into()),
        ..Default::default()
    };
    let outcome = finish(&f.context().await, &opts).await.unwrap();
    assert_eq!(outcome.status, Status::AlreadyMerged);
}

#[tokio::test]
async fn start_refuses_a_version_whose_tag_exists() {
    let f = Fixture::new().await;
    let source = f.merge("a.txt", "a");
    f.check(&source, Some("success")).await;
    let command = format!("{}; echo x > new.txt", BUMP.replace("1.1.0", "1.0.0"));
    let err = f.start(&command).await.unwrap_err().to_string();
    assert!(err.contains("the tag v1.0.0 exists already"), "{err}");
}

#[tokio::test]
async fn start_never_goes_back_before_the_last_release() {
    let f = Fixture::new().await;
    let source = f.merge("a.txt", "a");
    f.check(&source, Some("success")).await;
    f.accept_new_pr().await;
    let release = f.start(BUMP).await.unwrap().commit.unwrap();
    git(&f.origin(), &["tag", "v1.1.0", &release]);
    let between = f.merge("b.txt", "b");
    f.check(&between, Some("success")).await;
    let work = f.work();
    git(&work, &["fetch", "-q", "origin"]);
    git(&work, &["merge", "-q", "--no-ff", "-m", "merge", &release]);
    git(&work, &["push", "-q", "origin", "main"]);

    // The merge itself hasn't passed, and `between` doesn't have 1.1.0 in it.
    let err = f.start(BUMP).await.unwrap_err().to_string();
    assert!(err.contains("none of the 1 commits on main"), "{err}");
}

#[tokio::test]
async fn a_prerelease_is_older_than_its_release() {
    let mut f = Fixture::new().await;
    // Git sorts v2.0.0-snapshot-release after v2.0.0-release.
    f.config.tag = Some("v{version}-release".into());
    f.merge("beta.txt", "x");
    git(&f.work(), &["tag", "v2.0.0-snapshot-release"]);
    let between = f.merge("between.txt", "x");
    f.check(&between, Some("success")).await;
    f.merge("final.txt", "x");
    git(&f.work(), &["tag", "v2.0.0-release"]);
    git(
        &f.work(),
        &[
            "push",
            "-q",
            "origin",
            "v2.0.0-snapshot-release",
            "v2.0.0-release",
        ],
    );
    let outcome = f.start(BUMP).await.unwrap();
    assert_eq!(outcome.status, Status::Nothing);
}

#[tokio::test]
async fn start_refuses_a_tag_that_git_does_not_accept() {
    let mut f = Fixture::new().await;
    f.config.tag = Some("v{version}.lock".into());
    let source = f.merge("a.txt", "a");
    f.check(&source, Some("success")).await;
    let err = f.start(BUMP).await.unwrap_err().to_string();
    assert!(err.contains("refs/tags/v1.1.0.lock"), "{err}");
    assert!(!f.remote_has("refs/heads/release/1.1.0"));
}

#[tokio::test]
async fn start_again_adds_labels_that_are_missing() {
    let mut f = Fixture::new().await;
    let source = f.merge("a.txt", "a");
    f.check(&source, Some("success")).await;
    f.accept_new_pr().await;
    let release = f.start(BUMP).await.unwrap().commit.unwrap();
    f.open_pr("release/1.1.0", &release).await;
    f.config.labels = vec!["release".into()];
    Mock::given(method("POST"))
        .and(path("/repos/o/r/issues/7/labels"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .expect(1)
        .mount(&f.server)
        .await;
    let outcome = f.start(BUMP).await.unwrap();
    assert_eq!(outcome.status, Status::Exists);
}

#[tokio::test]
async fn start_has_nothing_to_do_right_after_a_release() {
    let f = Fixture::new().await;
    let outcome = f.start(BUMP).await.unwrap();
    assert_eq!(outcome.status, Status::Nothing);

    let source = f.merge("a.txt", "a");
    f.check(&source, Some("success")).await;
    let outcome = f.start("true").await.unwrap();
    assert_eq!(outcome.status, Status::Nothing);
}

#[tokio::test]
async fn start_reports_a_version_command_that_misbehaves() {
    let f = Fixture::new().await;
    let source = f.merge("a.txt", "a");
    f.check(&source, Some("success")).await;
    for (command, expected) in [
        ("exit 3", "version command failed"),
        ("echo x > new.txt", "wrote no version"),
        (
            r#"echo x > new.txt; echo '1.0 --force' > "$COMMUNIQUE_VERSION_FILE""#,
            "invalid version",
        ),
        (
            "echo x > new.txt; git add -A; git -c user.name=x -c user.email=x commit -qm x",
            "made a commit",
        ),
    ] {
        let err = f.start(command).await.unwrap_err().to_string();
        assert!(err.contains(expected), "{command}: {err}");
    }
    assert!(!f.remote_has("refs/heads/release/"));
    assert_eq!(git(&f.work(), &["worktree", "list"]).lines().count(), 1);
}

#[tokio::test]
async fn start_explains_a_branch_named_release() {
    let f = Fixture::new().await;
    git(&f.origin(), &["branch", "release", "main"]);
    let err = f.start(BUMP).await.unwrap_err().to_string();
    assert!(err.contains("branch named `release`"), "{err}");
}

#[tokio::test]
async fn start_ignores_release_branches_of_forks() {
    let f = Fixture::new().await;
    let source = f.merge("a.txt", "a");
    f.check(&source, Some("success")).await;
    f.pr("release/9.9.9", &source, "someone/r").await;
    f.accept_new_pr().await;
    let outcome = f.start(BUMP).await.unwrap();
    assert_eq!(outcome.status, Status::Started);
}

#[tokio::test]
async fn finish_merges_a_published_release_with_a_merge_commit() {
    let f = Fixture::new().await;
    assert_eq!(f.finish().await.unwrap().status, Status::Nothing);
    let release = f.published().await;
    f.merge("b.txt", "meanwhile");
    Mock::given(method("PUT"))
        .and(path("/repos/o/r/pulls/7/merge"))
        .and(body_partial_json(
            json!({"merge_method": "merge", "sha": release}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"sha": "abc"})))
        .expect(1)
        .mount(&f.server)
        .await;
    f.get(
        "/repos/o/r/git/commits/abc",
        json!({"parents": [{"sha": "other"}, {"sha": release}]}),
    )
    .await;

    let outcome = finish(
        &f.context().await,
        &FinishOptions {
            version: Some("v1.1.0".into()),
            dry_run: true,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(outcome.status, Status::DryRun);

    let outcome = f.finish().await.unwrap();
    assert_eq!(outcome.status, Status::Merged);
    assert_eq!(outcome.merge_commit.as_deref(), Some("abc"));
}

#[tokio::test]
async fn finish_lists_conflicts_and_merges_nothing() {
    let f = Fixture::new().await;
    let release = f.published().await;
    let main = f.merge("version.txt", "something else");
    // No merge request is mocked, so an attempt would fail differently.
    let err = f.finish().await.unwrap_err().to_string();
    assert!(
        err.contains("conflicts with main in:\n  version.txt"),
        "{err}"
    );
    assert!(err.contains("git merge origin/main"), "{err}");
    assert_eq!(f.remote("refs/heads/main"), main);
    assert_eq!(f.remote("refs/heads/release/1.1.0"), release);
}

#[tokio::test]
async fn finish_lists_a_conflict_that_appears_while_it_runs() {
    let f = Fixture::new().await;
    f.published().await;
    let work = f.work();
    Mock::given(method("PUT"))
        .respond_with(move |_: &wiremock::Request| {
            // Somebody merges just before GitHub looks at our request.
            std::fs::write(work.join("version.txt"), "9.9.9").unwrap();
            git(&work, &["add", "-A"]);
            git(&work, &["commit", "-q", "-m", "feat: conflict"]);
            git(&work, &["push", "-q", "origin", "main"]);
            ResponseTemplate::new(405).set_body_json(json!({"message": "Merge conflict"}))
        })
        .expect(1)
        .mount(&f.server)
        .await;
    f.get(
        "/repos/o/r/pulls/7",
        json!({"number": 7, "html_url": "u", "state": "open", "merged_at": null,
            "merge_commit_sha": null, "head": {"ref": "x", "sha": "x", "repo": null}}),
    )
    .await;
    let err = f.finish().await.unwrap_err().to_string();
    assert!(err.contains("\n  version.txt\n"), "{err}");
}

#[tokio::test]
async fn finish_accepts_a_conflict_resolved_on_the_release_branch() {
    let f = Fixture::new().await;
    f.published().await;
    f.merge("version.txt", "something else");
    let work = f.work();
    git(&work, &["fetch", "-q", "origin"]);
    git(&work, &["switch", "-q", "release/1.1.0"]);
    git(
        &work,
        &["merge", "-q", "-X", "ours", "-m", "resolve", "main"],
    );
    git(&work, &["push", "-q", "origin", "release/1.1.0"]);
    let head = git(&work, &["rev-parse", "HEAD"]);
    f.server.reset().await;
    f.get("/repos/o/r", json!({"default_branch": "main"})).await;
    f.open_pr("release/1.1.0", &head).await;
    Mock::given(method("PUT"))
        .and(body_partial_json(json!({"sha": head})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"sha": "abc"})))
        .mount(&f.server)
        .await;
    f.get(
        "/repos/o/r/git/commits/abc",
        json!({"parents": [{"sha": "other"}, {"sha": head}]}),
    )
    .await;
    assert_eq!(f.finish().await.unwrap().status, Status::Merged);
}

async fn finish_tested(f: &Fixture, sha: &str, dry_run: bool) -> Result<Outcome> {
    let opts = FinishOptions {
        tested_commit: Some(sha.into()),
        dry_run,
        ..Default::default()
    };
    finish(&f.context().await, &opts).await
}

/// Put another commit on the release branch.
fn push_to_release(work: &Path) -> String {
    git(work, &["fetch", "-q", "origin"]);
    git(work, &["switch", "-q", "release/1.1.0"]);
    git(
        work,
        &["commit", "-q", "--allow-empty", "-m", "fix: untested"],
    );
    git(work, &["push", "-q", "origin", "release/1.1.0"]);
    git(work, &["rev-parse", "HEAD"])
}

#[tokio::test]
async fn finish_merges_the_tested_commit() {
    let f = Fixture::new().await;
    let release = f.published().await;
    Mock::given(method("PUT"))
        .and(body_partial_json(json!({"sha": release})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"sha": "abc"})))
        .expect(1)
        .mount(&f.server)
        .await;
    f.get(
        "/repos/o/r/git/commits/abc",
        json!({"parents": [{"sha": "other"}, {"sha": release}]}),
    )
    .await;
    let outcome = finish_tested(&f, &release, false).await.unwrap();
    assert_eq!(outcome.status, Status::Merged);
}

#[tokio::test]
async fn finish_refuses_a_commit_newer_than_the_tested_one() {
    let f = Fixture::new().await;
    let release = f.published().await;
    let newer = push_to_release(&f.work());
    f.server.reset().await;
    f.get("/repos/o/r", json!({"default_branch": "main"})).await;
    f.open_pr("release/1.1.0", &newer).await;
    Mock::given(method("PUT"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&f.server)
        .await;
    for dry_run in [true, false] {
        let err = finish_tested(&f, &release, dry_run).await.unwrap_err();
        let err = err.to_string();
        assert!(
            err.contains(&format!("release/1.1.0 is at {}", short(&newer))),
            "{err}"
        );
        assert!(err.contains(short(&release)), "{err}");
    }
}

#[tokio::test]
async fn finish_refuses_a_push_that_arrives_while_it_runs() {
    let f = Fixture::new().await;
    let release = f.published().await;
    let work = f.work();
    Mock::given(method("PUT"))
        .and(body_partial_json(json!({"sha": release})))
        .respond_with(move |_: &wiremock::Request| {
            push_to_release(&work);
            ResponseTemplate::new(409).set_body_json(
                json!({"message": "Head branch was modified. Review and try the merge again."}),
            )
        })
        // It must not try again with the new commit.
        .expect(1)
        .mount(&f.server)
        .await;
    f.get(
        "/repos/o/r/pulls/7",
        json!({"number": 7, "html_url": "u", "state": "open", "merged_at": null,
            "merge_commit_sha": null, "head": {"ref": "x", "sha": "x", "repo": null}}),
    )
    .await;
    let err = finish_tested(&f, &release, false).await.unwrap_err();
    let err = err.to_string();
    let newer = f.remote("refs/heads/release/1.1.0");
    assert_ne!(newer, release);
    assert!(
        err.contains(&format!("release/1.1.0 is at {}", short(&newer))),
        "{err}"
    );
    assert!(!err.contains("Run it again"), "{err}");
}

#[tokio::test]
async fn finish_needs_the_full_hash_of_the_tested_commit() {
    let f = Fixture::new().await;
    let release = f.published().await;
    for sha in ["", "main", &release[..10]] {
        let err = finish_tested(&f, sha, false).await.unwrap_err().to_string();
        assert!(err.contains("full commit hash"), "{err}");
    }
}

#[tokio::test]
async fn finish_refuses_a_tag_that_is_not_the_release_commit() {
    let f = Fixture::new().await;
    let finish = async |version: &str| {
        finish(
            &f.context().await,
            &FinishOptions {
                version: Some(version.into()),
                ..Default::default()
            },
        )
        .await
        .unwrap_err()
        .to_string()
    };
    assert!(finish("1.1.0").await.contains("isn't published yet"));
    let other = f.merge("a.txt", "a");
    git(&f.origin(), &["tag", "v1.1.0", &other]);
    assert!(finish("1.1.0").await.contains("isn't a commit made by"));
    assert!(finish("nonsense").await.contains("neither a version"));
}

#[tokio::test]
async fn finish_refuses_a_branch_that_was_replaced_after_publishing() {
    let f = Fixture::new().await;
    f.published().await;
    let other = f.merge("b.txt", "b");
    git(&f.origin(), &["branch", "-f", "release/1.1.0", &other]);
    f.server.reset().await;
    f.get("/repos/o/r", json!({"default_branch": "main"})).await;
    f.open_pr("release/1.1.0", &other).await;
    let err = f.finish().await.unwrap_err().to_string();
    assert!(err.contains("isn't on release/1.1.0"), "{err}");
}

#[tokio::test]
async fn finish_says_why_github_refuses() {
    let f = Fixture::new().await;
    f.published().await;
    Mock::given(method("PUT"))
        .respond_with(
            ResponseTemplate::new(405)
                .set_body_json(json!({"message": "Merge commits are not allowed"})),
        )
        .mount(&f.server)
        .await;
    f.get(
        "/repos/o/r/pulls/7",
        json!({"number": 7, "html_url": "u", "state": "open", "merged_at": null,
            "merge_commit_sha": "test-merge", "head": {"ref": "x", "sha": "x", "repo": null}}),
    )
    .await;
    let err = f.finish().await.unwrap_err().to_string();
    assert!(err.contains("Merge commits are not allowed"), "{err}");
}

#[tokio::test]
async fn required_checks_come_from_rulesets_and_branch_protection() {
    let f = Fixture::new().await;
    f.server.reset().await;
    f.get("/repos/o/r", json!({"default_branch": "main"})).await;
    f.get(
        "/repos/o/r/rules/branches/main",
        json!([{"type": "deletion"}, {"type": "required_status_checks", "parameters": {
            "required_status_checks": [{"context": "a", "integration_id": 1}]}}]),
    )
    .await;
    f.get(
        "/repos/o/r/branches/main",
        json!({"protection": {"required_status_checks": {"enforcement_level": "non_admins",
            "checks": [{"context": "b", "app_id": -1}, {"context": "a", "app_id": 1}]}}}),
    )
    .await;
    let checks = f.context().await.api.required_checks("main").await.unwrap();
    let names: Vec<_> = checks.iter().map(|c| (c.name.as_str(), c.app)).collect();
    assert_eq!(names, [("a", Some(1)), ("b", None)]);
}

#[test]
fn versions_and_tags() {
    for good in [
        "1.2.3",
        "2026.12.22",
        "2.0.0-beta.1",
        "1.0",
        "1.0.0+build.5",
    ] {
        assert!(is_version(good), "{good}");
    }
    for bad in [
        "",
        "1",
        "v1.2.3",
        "1.2.3 ",
        "1.2.3/../x",
        "1..2",
        "-1.2",
        "1.2.3-a..b",
    ] {
        assert!(!is_version(bad), "{bad}");
    }
    let config = ReleaseConfig::default();
    assert_eq!(config.version_of_tag("v1.2.3"), Some("1.2.3"));
    // A subcrate's tag also starts with a v.
    assert_eq!(config.version_of_tag("vfox-v1.2.3"), None);
    let config: ReleaseConfig = toml::from_str("tag = \"cli/{version}\"").unwrap();
    assert_eq!(config.version_of_tag("cli/1.2.3"), Some("1.2.3"));
    assert_eq!(config.tag_for("1.2.4"), "cli/1.2.4");
}

#[test]
fn git_errors_never_show_credentials() {
    assert_eq!(
        repo::redact("fatal: unable to access 'https://user:secret@github.com/o/r/'"),
        "fatal: unable to access 'https://github.com/o/r/'"
    );
}

#[test]
fn configuration_errors_name_the_key() {
    let config: ReleaseConfig = toml::from_str("tag = \"v1\"").unwrap();
    assert!(
        config
            .validate()
            .unwrap_err()
            .to_string()
            .contains("release.tag")
    );
    assert!(toml::from_str::<ReleaseConfig>("version_comand = \"x\"").is_err());
}

#[test]
fn the_origin_must_be_the_released_repository() {
    for url in [
        "https://github.com/acme/tool",
        "https://github.com/Acme/tool.git",
        "git@github.com:acme/tool.git",
        "ssh://git@work-alias/acme/tool/",
        "work-alias:acme/tool",
    ] {
        assert!(super::names_repo(url, "acme/tool"), "{url}");
    }
    for url in [
        "https://github.com/fork/tool",
        "git@work-alias:fork/tool.git",
        "https://github.com/acme/tool2",
        "/srv/git/tool.git",
    ] {
        assert!(!super::names_repo(url, "acme/tool"), "{url}");
    }
    assert_eq!(
        super::without_credentials("https://user:secret@example.com/acme/tool"),
        "https://example.com/acme/tool"
    );
}
