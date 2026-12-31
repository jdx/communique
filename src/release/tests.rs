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
async fn start_notices_that_the_base_branch_was_rewritten() {
    let f = Fixture::new().await;
    let source = f.merge("a.txt", "a");
    f.check(&source, Some("success")).await;
    f.accept_new_pr().await;
    let release = f.start(BUMP).await.unwrap().commit.unwrap();
    f.open_pr("release/1.1.0", &release).await;

    let work = f.work();
    git(&work, &["reset", "-q", "--hard", "v1.0.0"]);
    git(&work, &["push", "-q", "--force", "origin", "main"]);
    let other = f.merge("b.txt", "b");
    f.check(&other, Some("success")).await;

    let outcome = f.start(BUMP).await.unwrap();
    assert_eq!(outcome.status, Status::Exists);
    assert_eq!(outcome.source, Some(source));
    assert_eq!(outcome.commit, Some(release.clone()));
    let err = f
        .start_with(StartOptions {
            version_command: Some(BUMP.into()),
            replace: true,
            ..Default::default()
        })
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("made from the newer"), "{err}");
    assert_eq!(f.remote("refs/heads/release/1.1.0"), release);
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
            ..Default::default()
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

async fn start_if_due(f: &Fixture) -> Result<Outcome> {
    f.start_with(StartOptions {
        version_command: Some(BUMP.into()),
        if_due: true,
        ..Default::default()
    })
    .await
}

/// Release 1.0.1 on a commit that is this many hours old.
fn released_hours_ago(f: &Fixture, hours: u64) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let work = f.work();
    let output = Command::new("git")
        .args(["commit", "-q", "--allow-empty", "-m", "chore: release"])
        .env(
            "GIT_COMMITTER_DATE",
            format!("{} +0000", now - hours * 3600),
        )
        .current_dir(&work)
        .output()
        .unwrap();
    assert!(output.status.success());
    git(&work, &["tag", "v1.0.1"]);
    git(&work, &["push", "-q", "origin", "main", "v1.0.1"]);
}

#[tokio::test]
async fn a_release_is_due_after_the_time_in_every() {
    for (hours, status) in [(150, Status::NotDue), (160, Status::DryRun)] {
        let mut f = Fixture::new().await;
        f.config.every = Some("7d".into());
        released_hours_ago(&f, hours);
        let source = f.merge("a.txt", "a");
        f.check(&source, Some("success")).await;
        let opts = |if_due| StartOptions {
            version_command: Some(BUMP.into()),
            if_due,
            dry_run: true,
            ..Default::default()
        };
        assert_eq!(f.start_with(opts(true)).await.unwrap().status, status);
        // By hand, a release starts at any time.
        assert_eq!(
            f.start_with(opts(false)).await.unwrap().status,
            Status::DryRun
        );
    }
}

#[tokio::test]
async fn a_release_is_only_due_with_a_tested_commit_of_the_right_type() {
    let mut f = Fixture::new().await;
    f.config.types = Some(vec!["fix".into()]);
    // Not even a failed check matters while there is nothing to release.
    let feature = f.merge("a.txt", "a");
    f.check(&feature, Some("failure")).await;
    assert_eq!(start_if_due(&f).await.unwrap().status, Status::NotDue);

    let newer = f.merge("b.txt", "b");
    f.check(&newer, Some("success")).await;
    let work = f.work();
    git(
        &work,
        &["commit", "-q", "--allow-empty", "-m", "fix(b)!: c"],
    );
    git(&work, &["push", "-q", "origin", "main"]);
    let fix = git(&work, &["rev-parse", "HEAD"]);
    // The fix is there, but the newest commit that passed doesn't have it.
    let outcome = start_if_due(&f).await.unwrap();
    assert_eq!(outcome.status, Status::NotDue);
    assert!(!f.remote_has("refs/heads/release/"));

    f.check(&fix, Some("success")).await;
    f.accept_new_pr().await;
    let outcome = start_if_due(&f).await.unwrap();
    assert_eq!(outcome.status, Status::Started);
    assert_eq!(outcome.source, Some(fix));
}

#[tokio::test]
async fn a_scheduled_release_waits_for_running_checks() {
    let mut f = Fixture::new().await;
    f.config.types = Some(vec!["feat".into()]);
    let source = f.merge("a.txt", "a");
    // No check at all may be a wrong name in the configuration.
    let error = start_if_due(&f).await.unwrap_err().to_string();
    assert!(error.contains("test is missing"), "{error}");

    f.check(&source, None).await;
    assert_eq!(start_if_due(&f).await.unwrap().status, Status::NotDue);
    // By hand, that is an error.
    let error = f.start(BUMP).await.unwrap_err().to_string();
    assert!(error.contains("test is pending"), "{error}");
}

#[tokio::test]
async fn no_other_check_hides_a_running_one() {
    // No result for `lint` at all, then every result that isn't a pass.
    for lint in [None, Some("skipped"), Some("failure")] {
        for order in [["lint", "test"], ["test", "lint"]] {
            let mut f = Fixture::new().await;
            f.config.types = Some(vec!["feat".into()]);
            f.config.checks = Some(order.map(String::from).to_vec());
            let source = f.merge("a.txt", "a");
            f.get(
                &format!("/repos/o/r/commits/{source}/check-runs"),
                json!({"check_runs": []}),
            )
            .await;
            for (name, conclusion) in [("lint", lint), ("test", None)] {
                if name == "lint" && lint.is_none() {
                    continue;
                }
                Mock::given(path(format!("/repos/o/r/commits/{source}/check-runs")))
                    .and(wiremock::matchers::query_param("check_name", name))
                    .respond_with(ResponseTemplate::new(200).set_body_json(
                        json!({"check_runs": [{"id": 1, "conclusion": conclusion}]}),
                    ))
                    .with_priority(1)
                    .mount(&f.server)
                    .await;
            }
            let outcome = start_if_due(&f).await.unwrap();
            assert_eq!(outcome.status, Status::NotDue, "{lint:?} {order:?}");
            assert!(outcome.message.contains("running"), "{}", outcome.message);
        }
    }
}

#[tokio::test]
async fn the_title_of_a_merge_commit_makes_a_release_due() {
    let mut f = Fixture::new().await;
    f.config.types = Some(vec!["fix".into()]);
    let work = f.work();
    git(&work, &["switch", "-q", "-c", "topic"]);
    git(
        &work,
        &["commit", "-q", "--allow-empty", "-m", "try something"],
    );
    git(&work, &["switch", "-q", "main"]);
    git(&work, &["merge", "-q", "--no-ff", "-m", "fix: b", "topic"]);
    git(&work, &["push", "-q", "origin", "main"]);
    let source = git(&work, &["rev-parse", "HEAD"]);
    f.check(&source, Some("success")).await;
    f.accept_new_pr().await;
    assert_eq!(start_if_due(&f).await.unwrap().status, Status::Started);
}

#[tokio::test]
async fn a_change_made_on_the_release_branch_keeps_its_merge_title() {
    let mut f = Fixture::new().await;
    f.config.types = Some(vec!["feat".into()]);
    let work = f.work();
    let commit = |message| git(&work, &["commit", "-q", "--allow-empty", "-m", message]);
    git(&work, &["switch", "-q", "-c", "topic"]);
    commit("chore: release 1.0.1");
    git(&work, &["tag", "v1.0.1"]);
    commit("try something");
    git(&work, &["switch", "-q", "main"]);
    commit("docs: a");
    // This merge is also the one that brings the release into the base branch.
    git(&work, &["merge", "-q", "--no-ff", "-m", "feat: b", "topic"]);
    git(&work, &["push", "-q", "origin", "main", "v1.0.1"]);
    let source = git(&work, &["rev-parse", "HEAD"]);
    f.check(&source, Some("success")).await;
    f.accept_new_pr().await;
    assert_eq!(start_if_due(&f).await.unwrap().status, Status::Started);
}

#[tokio::test]
async fn merging_a_release_back_makes_no_release_due() {
    let mut f = Fixture::new().await;
    f.config.types = Some(vec!["chore".into()]);
    let work = f.work();
    git(&work, &["switch", "-q", "-c", "release/1.0.1"]);
    git(
        &work,
        &[
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "chore: release 1.0.1",
        ],
    );
    git(&work, &["tag", "v1.0.1"]);
    git(&work, &["switch", "-q", "main"]);
    // Merged while the release was being published.
    git(&work, &["commit", "-q", "--allow-empty", "-m", "docs: a"]);
    let back = "chore: merge v1.0.1 back into main (#7)";
    git(
        &work,
        &["merge", "-q", "--no-ff", "-m", back, "release/1.0.1"],
    );
    git(&work, &["push", "-q", "origin", "main", "v1.0.1"]);
    let source = f.merge("a.txt", "a");
    f.check(&source, Some("success")).await;
    let outcome = start_if_due(&f).await.unwrap();
    assert_eq!(outcome.status, Status::NotDue);
    assert!(
        outcome.message.contains("no tested commit"),
        "{}",
        outcome.message
    );

    // Another merge of that type counts.
    git(&work, &["switch", "-q", "-c", "topic"]);
    git(
        &work,
        &["commit", "-q", "--allow-empty", "-m", "try something"],
    );
    git(&work, &["switch", "-q", "main"]);
    git(
        &work,
        &[
            "merge",
            "-q",
            "--no-ff",
            "-m",
            "chore: merge develop back into main (#8)",
            "topic",
        ],
    );
    git(&work, &["push", "-q", "origin", "main"]);
    let source = git(&work, &["rev-parse", "HEAD"]);
    f.check(&source, Some("success")).await;
    f.accept_new_pr().await;
    assert_eq!(start_if_due(&f).await.unwrap().status, Status::Started);
}

#[tokio::test]
async fn a_scheduled_release_only_fails_once_no_check_is_running() {
    let mut f = Fixture::new().await;
    f.config.types = Some(vec!["feat".into()]);
    let broken = f.merge("a.txt", "a");
    f.check(&broken, Some("failure")).await;
    // The fix for it may still pass, so the next run looks again.
    let fix = f.merge("b.txt", "b");
    check_runs(&f, &fix, 1, json!([{"id": 1, "conclusion": null}])).await;
    assert_eq!(start_if_due(&f).await.unwrap().status, Status::NotDue);

    f.check(&fix, Some("failure")).await;
    let error = start_if_due(&f).await.unwrap_err().to_string();
    assert!(error.contains("none of the 2 commits"), "{error}");
}

#[tokio::test]
async fn a_release_is_never_due_without_a_rule() {
    let f = Fixture::new().await;
    f.merge("a.txt", "a");
    let error = start_if_due(&f).await.unwrap_err().to_string();
    assert!(error.contains("`every` or `types`"), "{error}");

    let mut f = Fixture::new().await;
    f.config.format = Some(0);
    f.config.condition = Some("days >= 7".into());
    let error = start_if_due(&f).await.unwrap_err().to_string();
    assert!(error.contains("release.if"), "{error}");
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
async fn finish_never_merges_while_a_check_is_running() {
    let f = Fixture::new().await;
    let release = f.published().await;
    accept_merge(&f, &release, 0).await;
    f.check(&release, None).await;
    let error = finish_waiting(&f, 500).await.unwrap_err().to_string();
    assert!(error.contains("test (pending)"), "{error}");
}

#[tokio::test]
async fn finish_stops_waiting_for_an_answer_that_takes_too_long() {
    let f = Fixture::new().await;
    let release = f.published().await;
    accept_merge(&f, &release, 0).await;
    Mock::given(path(format!("/repos/o/r/commits/{release}/check-runs")))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"check_runs": [{"id": 1, "conclusion": "success"}]}))
                .set_delay(std::time::Duration::from_secs(20)),
        )
        .with_priority(1)
        .mount(&f.server)
        .await;
    let error = finish_waiting(&f, 500).await.unwrap_err().to_string();
    assert!(error.contains("an answer from GitHub"), "{error}");
}

#[tokio::test]
async fn a_failed_status_is_not_hidden_by_a_passed_run() {
    let mut f = Fixture::new().await;
    // A required check of a certain app never looks at statuses.
    f.config.checks = Some(vec!["test".into()]);
    Mock::given(path("/repos/o/r/rules/branches/main"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .with_priority(1)
        .mount(&f.server)
        .await;
    let release = f.published().await;
    accept_merge(&f, &release, 0).await;
    check_runs(&f, &release, 9, json!([{"id": 1, "conclusion": "success"}])).await;
    Mock::given(path(format!("/repos/o/r/commits/{release}/status")))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"statuses": [{"context": "test", "state": "failure"}]})),
        )
        .with_priority(1)
        .mount(&f.server)
        .await;
    let error = finish_waiting(&f, 60_000).await.unwrap_err().to_string();
    assert!(error.contains("checks failed"), "{error}");
}

/// Answer the next `times` requests for the check `test` with these runs.
async fn check_runs(f: &Fixture, sha: &str, times: u64, runs: Value) {
    Mock::given(path(format!("/repos/o/r/commits/{sha}/check-runs")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"check_runs": runs})))
        .up_to_n_times(times)
        .with_priority(2)
        .mount(&f.server)
        .await;
}

async fn finish_waiting(f: &Fixture, limit: u64) -> Result<Outcome> {
    finish(
        &f.context().await,
        &FinishOptions {
            wait: Some(std::time::Duration::from_millis(limit)),
            ..Default::default()
        },
    )
    .await
}

async fn accept_merge(f: &Fixture, head: &str, times: u64) {
    Mock::given(method("PUT"))
        .and(path("/repos/o/r/pulls/7/merge"))
        .and(body_partial_json(json!({"sha": head})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"sha": "abc"})))
        .expect(times)
        .mount(&f.server)
        .await;
    f.get(
        "/repos/o/r/git/commits/abc",
        json!({"parents": [{"sha": "x"}, {"sha": head}]}),
    )
    .await;
}

#[tokio::test]
async fn finish_waits_for_the_required_checks() {
    let f = Fixture::new().await;
    let release = f.published().await;
    accept_merge(&f, &release, 1).await;
    check_runs(&f, &release, 1, json!([])).await;
    check_runs(
        &f,
        &release,
        2,
        json!([{"id": 1, "conclusion": "cancelled"}, {"id": 2, "conclusion": null}]),
    )
    .await;
    check_runs(
        &f,
        &release,
        9,
        json!([{"id": 1, "conclusion": "cancelled"}, {"id": 2, "conclusion": "success"}]),
    )
    .await;
    let outcome = finish_waiting(&f, 60_000).await.unwrap();
    assert_eq!(outcome.status, Status::Merged);
}

#[tokio::test]
async fn finish_merges_nothing_when_a_check_fails_or_takes_too_long() {
    let f = Fixture::new().await;
    let release = f.published().await;
    accept_merge(&f, &release, 0).await;
    check_runs(&f, &release, 1, json!([{"id": 1, "conclusion": "failure"}])).await;
    let error = finish_waiting(&f, 60_000).await.unwrap_err().to_string();
    assert!(error.contains("checks failed"), "{error}");
    assert!(error.contains("finish 1.1.0"), "{error}");

    // Without a mock, no check has started.
    let error = finish_waiting(&f, 1_000).await.unwrap_err().to_string();
    assert!(error.contains("still waits for: test (missing)"), "{error}");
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

/// A crate as version 1.0.0, released as `cargo-v1.0.0`.
async fn crate_fixture() -> Fixture {
    let mut f = Fixture::new().await;
    f.config.version = Some(VersionRule::Cargo);
    f.config.tag = Some("cargo-v{version}".into());
    let work = f.work();
    std::fs::create_dir(work.join("src")).unwrap();
    std::fs::write(work.join("src/lib.rs"), "").unwrap();
    std::fs::write(work.join("src/old.rs"), "").unwrap();
    std::fs::write(
        work.join("Cargo.toml"),
        "[package]\nname = \"example\"\nversion = \"1.0.0\" # ours\nedition = \"2021\"\n\
         include = [\"src\"]\n",
    )
    .unwrap();
    std::fs::write(
        work.join("Cargo.lock"),
        "version = 3\n\n[[package]]\nname = \"example\"\nversion = \"1.0.0\"\n",
    )
    .unwrap();
    f.merge("CHANGELOG.md", "# Changelog\n");
    git(&work, &["tag", "cargo-v1.0.0"]);
    git(&work, &["push", "-q", "origin", "cargo-v1.0.0"]);
    f
}

/// Commit a change of one file with this message. No content deletes the file.
async fn change(f: &Fixture, file: &str, content: Option<&str>, message: &str) {
    let work = f.work();
    match content {
        Some(content) => std::fs::write(work.join(file), content).unwrap(),
        None => std::fs::remove_file(work.join(file)).unwrap(),
    }
    git(&work, &["add", "-A"]);
    git(&work, &["commit", "-q", "-m", message]);
    git(&work, &["push", "-q", "origin", "main"]);
    let sha = git(&work, &["rev-parse", "HEAD"]);
    f.check(&sha, Some("success")).await;
}

#[tokio::test]
async fn start_sets_the_version_of_a_crate() {
    let f = crate_fixture().await;
    change(&f, "src/lib.rs", Some("//! x"), "feat: say x (#1)").await;
    // Not in the crate, so it doesn't make a major version.
    change(&f, "ci.txt", Some("x"), "ci!: test elsewhere (#2)").await;
    f.accept_new_pr().await;

    let outcome = f.start_with(StartOptions::default()).await.unwrap();
    assert_eq!(outcome.status, Status::Started);
    assert_eq!(outcome.version.as_deref(), Some("1.1.0"));
    assert_eq!(outcome.tag.as_deref(), Some("cargo-v1.1.0"));
    let show = |file: &str| {
        let file = format!("release/1.1.0:{file}");
        git(&f.origin(), &["show", &file])
    };
    assert!(show("Cargo.toml").contains("version = \"1.1.0\" # ours"));
    assert!(show("Cargo.lock").contains("version = \"1.1.0\""));
    assert!(show("CHANGELOG.md").contains("Say x"));
    let changed = ["diff", "--name-only", "main", "release/1.1.0"];
    assert_eq!(
        git(&f.origin(), &changed),
        "CHANGELOG.md\nCargo.lock\nCargo.toml"
    );
}

#[tokio::test]
async fn start_only_counts_commits_that_change_the_crate() {
    let f = crate_fixture().await;
    let dry_run = || {
        f.start_with(StartOptions {
            dry_run: true,
            ..Default::default()
        })
    };
    change(&f, "ci.txt", Some("x"), "feat: test elsewhere").await;
    let outcome = dry_run().await.unwrap();
    assert_eq!(outcome.status, Status::Nothing, "{}", outcome.message);

    // The crate doesn't have this file any more.
    change(&f, "src/old.rs", None, "fix!: remove old").await;
    let outcome = dry_run().await.unwrap();
    assert_eq!(outcome.version.as_deref(), Some("2.0.0"));

    // A command that is passed comes before the setting.
    let command = format!("{BUMP}; printf 3.0.0 > \"$COMMUNIQUE_VERSION_FILE\"");
    let outcome = f
        .start_with(StartOptions {
            version_command: Some(command),
            dry_run: true,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(outcome.version.as_deref(), Some("3.0.0"));
}

#[tokio::test]
async fn start_explains_what_it_cant_do_with_a_crate() {
    let f = crate_fixture().await;
    let error = || async {
        let result = f.start_with(StartOptions::default()).await;
        result.unwrap_err().to_string()
    };
    let manifest = |version: &str, rest: &str| {
        format!("[package]\nname = \"example\"\nversion = \"{version}\"\n{rest}")
    };
    let set = manifest("1.5.0", "");
    change(&f, "Cargo.toml", Some(&set), "chore: a").await;
    assert!(error().await.contains("no tag cargo-v1.5.0"));

    let set = manifest("2.0.0-beta.1", "");
    change(&f, "Cargo.toml", Some(&set), "chore: b").await;
    assert!(error().await.contains("not after 2.0.0-beta.1"));

    let work = f.work();
    std::fs::create_dir_all(work.join("other/src")).unwrap();
    std::fs::write(work.join("other/src/lib.rs"), "").unwrap();
    let other = "[package]\nname = \"other\"\nversion = \"1.0.0\"\n";
    std::fs::write(work.join("other/Cargo.toml"), other).unwrap();
    let set = manifest("1.0.0", "[workspace]\nmembers = [\"other\"]\n");
    change(&f, "Cargo.toml", Some(&set), "chore: c").await;
    assert!(error().await.contains("one version for all crates"));
    assert!(!f.remote_has("refs/heads/release/"));
    assert_eq!(git(&f.work(), &["worktree", "list"]).lines().count(), 1);
}

#[tokio::test]
async fn start_finds_a_breaking_change_wherever_it_is_named() {
    let version = |f: Fixture| async move {
        let outcome = f
            .start_with(StartOptions {
                dry_run: true,
                ..Default::default()
            })
            .await
            .unwrap();
        outcome.version.unwrap()
    };

    // In a correction of an earlier change.
    let f = crate_fixture().await;
    let entry = "- Breaking: `x` is gone.\n  Upgrade: Use `y`.\n";
    std::fs::create_dir(f.work().join("changes")).unwrap();
    change(&f, "src/lib.rs", Some("//! x"), "fix: adjust x (#5)").await;
    change(&f, "changes/5.md", Some(entry), "docs: correct #5 (#6)").await;
    assert_eq!(version(f).await, "2.0.0");

    // In an entry that nothing links to a change.
    let f = crate_fixture().await;
    std::fs::create_dir(f.work().join("changes")).unwrap();
    change(&f, "src/lib.rs", Some("//! x"), "fix: adjust x").await;
    change(&f, "changes/x.md", Some(entry), "docs: say it").await;
    assert_eq!(version(f).await, "2.0.0");

    // In such an entry that a merge brought in.
    let f = crate_fixture().await;
    let work = f.work();
    change(&f, "src/lib.rs", Some("//! x"), "fix: adjust x").await;
    git(&work, &["checkout", "-q", "-b", "topic"]);
    std::fs::create_dir(work.join("changes")).unwrap();
    std::fs::write(work.join("changes/x.md"), entry).unwrap();
    std::fs::write(work.join("ci.txt"), "x").unwrap();
    git(&work, &["add", "-A"]);
    git(&work, &["commit", "-q", "-m", "docs: say it"]);
    // The merge doesn't bring in what the branch took back.
    git(&work, &["rm", "-q", "ci.txt"]);
    git(&work, &["commit", "-q", "-m", "chore: clean up"]);
    git(&work, &["checkout", "-q", "main"]);
    let message = "docs: say it (#1)";
    git(&work, &["merge", "-q", "--no-ff", "-m", message, "topic"]);
    git(&work, &["push", "-q", "origin", "main"]);
    let sha = git(&work, &["rev-parse", "HEAD"]);
    f.check(&sha, Some("success")).await;
    assert_eq!(version(f).await, "2.0.0");

    // Only in the message of a merge.
    for (file, expected) in [("src/lib.rs", "2.0.0"), ("ci.txt", "1.0.1")] {
        let f = crate_fixture().await;
        change(&f, "src/old.rs", Some("//! x"), "fix: say x").await;
        let work = f.work();
        git(&work, &["checkout", "-q", "-b", "topic"]);
        std::fs::write(work.join(file), "//! y").unwrap();
        git(&work, &["add", "-A"]);
        git(&work, &["commit", "-q", "-m", "fix: adjust"]);
        git(&work, &["checkout", "-q", "main"]);
        let message = "feat!: replace the API (#1)";
        git(&work, &["merge", "-q", "--no-ff", "-m", message, "topic"]);
        git(&work, &["push", "-q", "origin", "main"]);
        let sha = git(&work, &["rev-parse", "HEAD"]);
        f.check(&sha, Some("success")).await;
        if expected == "1.0.1" {
            // A correction of that merge isn't about the crate either.
            std::fs::create_dir(work.join("changes")).unwrap();
            change(&f, "changes/1.md", Some(entry), "docs: correct #1 (#2)").await;
        }
        assert_eq!(version(f).await, expected, "{file}");
    }
}

/// Two crates that share a version, one that keeps its own, and version 1.0.0.
async fn workspace_fixture() -> Fixture {
    let mut f = Fixture::new().await;
    f.config.version = Some(VersionRule::Cargo);
    f.config.tag = Some("cargo-v{version}".into());
    let work = f.work();
    for (file, text) in [
        (
            "Cargo.toml",
            "[workspace]\nmembers = [\"crates/*\"]\nresolver = \"2\"\n\n[workspace.package]\n\
             version = \"1.0.0\" # all\n\n[workspace.dependencies]\n\
             core = { path = \"crates/core\", version = \"=1.0.0\" }\n",
        ),
        (
            "crates/core/Cargo.toml",
            "[package]\nname = \"core\"\nversion.workspace = true\nedition = \"2021\"\n",
        ),
        (
            "crates/app/Cargo.toml",
            "[package]\nname = \"app\"\nversion.workspace = true\nedition = \"2021\"\n\n\
             [dependencies]\ncore.workspace = true\n",
        ),
        (
            "crates/tests/Cargo.toml",
            "[package]\nname = \"tests\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\
             publish = false\n\n[target.'cfg(unix)'.dev-dependencies]\n\
             ours = { package = \"app\", path = \"../app\", version = \"1.0.0\" }\n",
        ),
        ("crates/core/src/lib.rs", ""),
        ("crates/app/src/lib.rs", ""),
        ("crates/tests/src/lib.rs", ""),
        (".gitignore", "target\n"),
    ] {
        let path = work.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let made = Command::new("cargo")
        .args(["generate-lockfile", "--offline"])
        .current_dir(&work)
        .status();
    assert!(made.unwrap().success());
    f.merge("CHANGELOG.md", "# Changelog\n");
    git(&work, &["tag", "cargo-v1.0.0"]);
    git(&work, &["push", "-q", "origin", "cargo-v1.0.0"]);
    f
}

#[tokio::test]
async fn start_sets_the_version_of_a_workspace() {
    let mut f = workspace_fixture().await;
    change(
        &f,
        "crates/tests/src/lib.rs",
        Some("//! x"),
        "feat!: test x",
    )
    .await;
    let outcome = f.start_with(StartOptions::default()).await.unwrap();
    assert_eq!(outcome.status, Status::Nothing, "{}", outcome.message);

    change(&f, "crates/app/src/lib.rs", Some("//! x"), "feat!: say x").await;
    f.config.after_version = Some("printf \"$COMMUNIQUE_VERSION\" > crates/app/help.txt".into());
    f.accept_new_pr().await;
    let outcome = f.start_with(StartOptions::default()).await.unwrap();
    assert_eq!(outcome.version.as_deref(), Some("2.0.0"));
    let show = |file: &str| {
        let file = format!("release/2.0.0:{file}");
        git(&f.origin(), &["show", &file])
    };
    let top = show("Cargo.toml");
    assert!(top.contains("version = \"2.0.0\" # all"), "{top}");
    assert!(top.contains("version = \"=2.0.0\""), "{top}");
    let tests = show("crates/tests/Cargo.toml");
    assert!(tests.contains("version = \"0.0.0\""), "{tests}");
    assert!(tests.contains("\"../app\", version = \"2.0.0\""), "{tests}");
    assert_eq!(show("Cargo.lock").matches("\"2.0.0\"").count(), 2);
    assert_eq!(show("crates/app/help.txt"), "2.0.0");
    let changed = ["diff", "--name-only", "main", "release/2.0.0"];
    assert_eq!(
        git(&f.origin(), &changed),
        "CHANGELOG.md\nCargo.lock\nCargo.toml\ncrates/app/help.txt\ncrates/tests/Cargo.toml"
    );
}

#[tokio::test]
async fn start_explains_what_it_cant_do_with_a_workspace() {
    let mut f = workspace_fixture().await;
    f.config.after_version = Some("git commit -q --allow-empty -m x".into());
    let error = || async {
        let result = f.start_with(StartOptions::default()).await;
        result.unwrap_err().to_string()
    };
    change(&f, "crates/app/src/lib.rs", Some("//! x"), "feat: say x").await;
    assert!(
        error()
            .await
            .contains("release.after_version made a commit")
    );

    let core = "[package]\nname = \"core\"\nversion = \"1.0.1\"\nedition = \"2021\"\n";
    change(&f, "crates/core/Cargo.toml", Some(core), "chore: a").await;
    // The requirement in the workspace doesn't fit either, but only cargo update minds.
    let error = error().await;
    assert!(error.contains("another one: core 1.0.1"), "{error}");
}

#[tokio::test]
async fn start_sets_the_version_after_the_last_tag() {
    let mut f = Fixture::new().await;
    f.config.version = Some(VersionRule::Tag);
    f.config.tag = Some("action-v{version}".into());
    f.config.version_files = vec!["package.json".into(), "VERSION".into()];
    let options = || StartOptions {
        dry_run: true,
        ..Default::default()
    };
    let work = f.work();
    std::fs::write(work.join("VERSION"), "1.0.0\n").unwrap();
    let package = "{\n  \"name\": \"x\",\n  \"version\": \"1.0.0\"\n}\n";
    f.merge("package.json", package);
    let sha = git(&work, &["rev-parse", "HEAD"]);
    f.check(&sha, Some("success")).await;
    let err = f.start_with(options()).await.unwrap_err().to_string();
    assert!(err.contains("make the first one by hand"), "{err}");

    git(&work, &["tag", "action-v1.0.0"]);
    git(&work, &["push", "-q", "origin", "action-v1.0.0"]);
    change(&f, "ci.txt", Some("x"), "chore(deps): update y").await;
    change(&f, "ci.txt", Some("y"), "Merge pull request #1 from o/r").await;
    let outcome = f.start_with(options()).await.unwrap();
    assert_eq!(outcome.status, Status::Nothing, "{}", outcome.message);

    // This says what the title of a commit doesn't.
    std::fs::create_dir(work.join("changes")).unwrap();
    let entry = "- Breaking: x is gone.\n  Upgrade: Use y.\n";
    change(&f, "changes/x.md", Some(entry), "docs: say it").await;
    let outcome = f.start_with(options()).await.unwrap();
    assert_eq!(outcome.version.as_deref(), Some("2.0.0"));
    change(&f, "changes/x.md", None, "docs: it isn't").await;

    change(&f, "action.yml", Some("x"), "feat: add x").await;
    f.accept_new_pr().await;
    let outcome = f.start_with(StartOptions::default()).await.unwrap();
    assert_eq!(outcome.tag.as_deref(), Some("action-v1.1.0"));
    let show = |file: &str| {
        let file = format!("release/1.1.0:{file}");
        git(&f.origin(), &["show", &file])
    };
    assert_eq!(show("VERSION"), "1.1.0");
    assert_eq!(
        show("package.json"),
        package.replace("1.0.0", "1.1.0").trim()
    );
    assert!(show("CHANGELOG.md").contains("Add x"));
}

#[tokio::test]
async fn a_prerelease_on_the_commit_of_its_release_doesnt_count() {
    let mut f = Fixture::new().await;
    f.config.version = Some(VersionRule::Tag);
    f.config.tag = Some("action-v{version}".into());
    let work = f.work();
    let tag = |name: &str| {
        git(&work, &["tag", name]);
        git(&work, &["push", "-q", "origin", name]);
    };
    let options = || StartOptions {
        dry_run: true,
        ..Default::default()
    };
    tag("action-v1.0.0-rc.1");
    change(&f, "action.yml", Some("x"), "fix: x").await;
    let err = f.start_with(options()).await.unwrap_err().to_string();
    assert!(err.contains("not after 1.0.0-rc.1"), "{err}");

    tag("action-v1.0.0-rc.2");
    tag("action-v1.0.0");
    change(&f, "action.yml", Some("y"), "fix: y").await;
    let outcome = f.start_with(options()).await.unwrap();
    assert_eq!(outcome.version.as_deref(), Some("1.0.1"));
}

#[tokio::test]
async fn start_reads_a_workspace_that_had_other_versions_before() {
    let f = workspace_fixture().await;
    let work = f.work();
    // At the last release, each crate still had a version of its own.
    let top = std::fs::read_to_string(work.join("Cargo.toml")).unwrap();
    let core = std::fs::read_to_string(work.join("crates/core/Cargo.toml")).unwrap();
    let app = std::fs::read_to_string(work.join("crates/app/Cargo.toml")).unwrap();
    let own = |text: &str| text.replace("version.workspace = true", "version = \"1.0.0\"");
    std::fs::write(work.join("crates/core/Cargo.toml"), own(&core)).unwrap();
    std::fs::write(work.join("crates/app/Cargo.toml"), own(&app)).unwrap();
    let old = top.replace("[workspace.package]\nversion = \"1.0.0\" # all\n", "");
    f.merge("Cargo.toml", &old);
    git(&work, &["tag", "-f", "cargo-v1.0.0"]);
    git(&work, &["push", "-qf", "origin", "cargo-v1.0.0"]);

    std::fs::write(work.join("crates/core/Cargo.toml"), &core).unwrap();
    std::fs::write(work.join("crates/app/Cargo.toml"), &app).unwrap();
    change(&f, "Cargo.toml", Some(&top), "feat: share the version").await;
    f.accept_new_pr().await;
    let outcome = f.start_with(StartOptions::default()).await.unwrap();
    assert_eq!(outcome.version.as_deref(), Some("1.1.0"));
}

#[tokio::test]
async fn files_outside_of_a_crate_count_if_it_contains_them() {
    let f = workspace_fixture().await;
    let work = f.work();
    let app = std::fs::read_to_string(work.join("crates/app/Cargo.toml")).unwrap();
    let app = app.replace(
        "[dependencies]",
        "[package.readme]\nworkspace = true\n\n[dependencies]",
    );
    let app = app.replace("edition", "license-file = \"../../LICENSE\"\nedition");
    let top = std::fs::read_to_string(work.join("Cargo.toml")).unwrap();
    let top = top.replace("# all", "\nreadme = \"README.md\"");
    std::fs::write(work.join("crates/app/Cargo.toml"), app).unwrap();
    std::fs::write(work.join("Cargo.toml"), top).unwrap();
    std::fs::write(work.join("LICENSE"), "x").unwrap();
    f.merge("README.md", "x");
    git(&work, &["tag", "-f", "cargo-v1.0.0"]);
    git(&work, &["push", "-qf", "origin", "cargo-v1.0.0"]);

    let version = || async {
        let options = StartOptions {
            dry_run: true,
            ..Default::default()
        };
        f.start_with(options).await.unwrap().version
    };
    change(&f, "OTHER.md", Some("y"), "fix: say y").await;
    assert_eq!(version().await, None);
    change(&f, "LICENSE", Some("y"), "fix: allow y").await;
    assert_eq!(version().await.as_deref(), Some("1.0.1"));
    change(&f, "README.md", Some("y"), "feat: explain y").await;
    assert_eq!(version().await.as_deref(), Some("1.1.0"));
}

#[tokio::test]
async fn another_crate_with_the_same_name_keeps_its_requirement() {
    let f = workspace_fixture().await;
    let work = f.work();
    let legacy = work.join("legacy");
    std::fs::create_dir_all(legacy.join("src")).unwrap();
    std::fs::write(legacy.join("src/lib.rs"), "").unwrap();
    let text = "[package]\nname = \"core\"\nversion = \"0.5.0\"\n";
    std::fs::write(legacy.join("Cargo.toml"), text).unwrap();
    let top = std::fs::read_to_string(work.join("Cargo.toml")).unwrap();
    let old = "old = { package = \"core\", path = \"legacy\", version = \"0.5\" }\n";
    let top = top.replace("[workspace]", "[workspace]\nexclude = [\"legacy\"]") + old;
    change(&f, "Cargo.toml", Some(&top), "fix: add old").await;
    f.accept_new_pr().await;
    let outcome = f.start_with(StartOptions::default()).await.unwrap();
    assert_eq!(outcome.version.as_deref(), Some("1.0.1"));
    let new = git(&f.origin(), &["show", "release/1.0.1:Cargo.toml"]);
    assert!(new.contains(old.trim()), "{new}");
    assert!(new.contains("version = \"=1.0.1\""), "{new}");
}

#[tokio::test]
async fn start_refuses_a_file_without_the_version() {
    let mut f = Fixture::new().await;
    f.config.version = Some(VersionRule::Tag);
    f.config.tag = Some("action-v{version}".into());
    let work = f.work();
    std::fs::write(work.join("VERSION"), "0.9.0\n").unwrap();
    f.merge("README.md", "1.0.0");
    git(&work, &["tag", "action-v1.0.0"]);
    git(&work, &["push", "-q", "origin", "action-v1.0.0"]);
    change(&f, "action.yml", Some("x"), "fix: x").await;
    for (file, message) in [
        ("VERSION", "doesn't have the version 1.0.0"),
        ("missing.json", "isn't in the repository"),
        ("../outside", "isn't in the repository"),
    ] {
        f.config.version_files = vec![file.into()];
        let result = f.start_with(StartOptions::default()).await;
        let err = result.unwrap_err().to_string();
        assert!(err.contains(message), "{err}");
    }
}

#[tokio::test]
async fn start_finds_nothing_after_a_release_was_merged_back() {
    let f = crate_fixture().await;
    let work = f.work();
    change(&f, "src/lib.rs", Some("//! x"), "fix: say x").await;
    f.accept_new_pr().await;
    let outcome = f.start_with(StartOptions::default()).await.unwrap();
    assert_eq!(outcome.version.as_deref(), Some("1.0.1"));

    change(&f, "ci.txt", Some("x"), "ci: adjust").await;
    git(&work, &["fetch", "-q", "origin"]);
    git(&work, &["tag", "cargo-v1.0.1", "origin/release/1.0.1"]);
    git(&work, &["push", "-q", "origin", "cargo-v1.0.1"]);
    let message = "chore: merge v1.0.1 back into main";
    git(
        &work,
        &["merge", "-q", "--no-ff", "-m", message, "cargo-v1.0.1"],
    );
    git(&work, &["push", "-q", "origin", "main"]);
    let sha = git(&work, &["rev-parse", "HEAD"]);
    f.check(&sha, Some("success")).await;
    let outcome = f.start_with(StartOptions::default()).await.unwrap();
    assert_eq!(outcome.version, None);
}

#[tokio::test]
async fn start_finds_what_only_a_merge_changed_and_ignores_a_local_tag() {
    let f = crate_fixture().await;
    let work = f.work();
    change(&f, "src/lib.rs", Some("//! x"), "feat: add x").await;
    git(&work, &["tag", "cargo-v1.0.1"]);
    change(&f, "src/lib.rs", Some("//! y"), "fix: say y").await;
    f.accept_new_pr().await;
    let outcome = f.start_with(StartOptions::default()).await.unwrap();
    assert_eq!(outcome.version.as_deref(), Some("1.1.0"));
    let changelog = git(&f.origin(), &["show", "release/1.1.0:CHANGELOG.md"]);
    assert!(changelog.to_lowercase().contains("add x"), "{changelog}");

    let f = crate_fixture().await;
    let work = f.work();
    git(&work, &["checkout", "-q", "-b", "topic"]);
    std::fs::write(work.join("ci.txt"), "x").unwrap();
    git(&work, &["add", "-A"]);
    git(&work, &["commit", "-q", "-m", "ci: adjust"]);
    git(&work, &["checkout", "-q", "main"]);
    git(&work, &["merge", "-q", "--no-ff", "--no-commit", "topic"]);
    std::fs::write(work.join("src/lib.rs"), "//! z").unwrap();
    git(
        &work,
        &["commit", "-q", "-a", "-m", "feat!: replace the API"],
    );
    git(&work, &["push", "-q", "origin", "main"]);
    let sha = git(&work, &["rev-parse", "HEAD"]);
    f.check(&sha, Some("success")).await;
    f.accept_new_pr().await;
    let outcome = f.start_with(StartOptions::default()).await.unwrap();
    assert_eq!(outcome.version.as_deref(), Some("2.0.0"));
}

#[tokio::test]
async fn start_adds_no_cargo_lock_and_notices_another_tag() {
    let f = crate_fixture().await;
    change(&f, "Cargo.lock", None, "chore: don't keep it").await;
    change(&f, "src/lib.rs", Some("//! x"), "fix: say x").await;
    f.accept_new_pr().await;
    let outcome = f.start_with(StartOptions::default()).await.unwrap();
    assert_eq!(outcome.version.as_deref(), Some("1.0.1"));
    let files = ["ls-tree", "--name-only", "release/1.0.1"];
    assert!(!git(&f.origin(), &files).contains("Cargo.lock"));

    git(&f.work(), &["tag", "-f", "cargo-v1.0.0", "v1.0.0"]);
    let options = StartOptions {
        dry_run: true,
        ..Default::default()
    };
    let error = f.start_with(options).await.unwrap_err().to_string();
    assert!(error.contains("another commit here"), "{error}");
}
