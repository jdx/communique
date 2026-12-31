//! Tests of `release stage`, with the GitHub of the tests of `release publish`.

use serde_json::json;

use super::files::sha256;
use super::publish_tests::{Fixture, SIGNER};
use super::stage::stage_with;
use super::*;

/// A folder with two files, their list, and a packslip.
async fn fixture() -> (Fixture, StageOptions) {
    let f = Fixture::new().await;
    std::fs::create_dir(f.dir.path().join("dist")).unwrap();
    f.write("dist/tool.tar.gz", "archive");
    f.write("dist/tool.bash", "completion");
    let list = format!(
        "{}  tool.tar.gz\n{}  tool.bash\n",
        sha256(b"archive"),
        sha256(b"completion")
    );
    let packslip = f.dir.path().join("packslip.sigstore.json");
    std::fs::write(&packslip, f.packslip_for(&f.commit, b"archive")).unwrap();
    let options = StageOptions {
        release: "release/1.1.0".into(),
        commit: f.commit.clone(),
        dir: f.dir.path().join("dist"),
        files: f.write("dist.txt", &list),
        packslip: Some(packslip),
        signer: Some(SIGNER.into()),
        title: Some("Title".into()),
        notes_file: Some(f.write("notes.md", "Text")),
        dry_run: false,
    };
    (f, options)
}

async fn run(f: &Fixture, options: &StageOptions) -> Result<Outcome> {
    stage_with(&f.access(), options, &f.packslip(&options.signer)?).await
}

/// It has to fail before it changes anything.
async fn refuses(f: &Fixture, options: &StageOptions, reason: &str) {
    let err = run(f, options).await.unwrap_err().to_string();
    assert!(err.contains(reason), "{err}");
    assert_eq!(f.state().writes, Vec::<String>::new());
}

#[tokio::test]
async fn fills_a_draft_that_can_be_published() {
    let (mut f, options) = fixture().await;
    let outcome = run(&f, &options).await.unwrap();
    assert_eq!(outcome.status, Status::Staged);
    {
        let state = f.state();
        assert_eq!(state.releases.len(), 1);
        let release = &state.releases[0];
        assert_eq!(release["draft"], true);
        assert_eq!(release["target_commitish"], f.commit.as_str());
        assert_eq!(release["name"], "Title");
        assert_eq!(release["body"], "Text");
        assert_eq!(release["assets"].as_array().unwrap().len(), 3);
        assert!(state.tags.is_empty(), "nothing is public");
    }

    // Its list is what `release publish` expects.
    f.options.files = Some(f.write("files.txt", &outcome.files.unwrap()));
    f.options.signer = Some(SIGNER.into());
    let outcome = f.publish().await.unwrap();
    assert_eq!(outcome.status, Status::Published);

    let err = run(&f, &options).await.unwrap_err().to_string();
    assert!(err.contains("already public"), "{err}");
    assert_eq!(f.state().releases.len(), 1);
}

#[tokio::test]
async fn a_dry_run_works_before_signing_and_changes_nothing() {
    let (f, mut options) = fixture().await;
    options.dry_run = true;
    options.packslip = None;
    let signer = options.signer.replace("release.yml".into());
    refuses(&f, &options, "the signer has to look like").await;
    options.signer = signer;
    let outcome = run(&f, &options).await.unwrap();
    assert_eq!(outcome.status, Status::DryRun);
    assert!(f.state().writes.is_empty());
}

#[tokio::test]
async fn a_half_filled_draft_is_never_published_and_the_next_run_replaces_it() {
    let (mut f, options) = fixture().await;
    f.state().upload_limit = Some(1);
    let err = run(&f, &options).await.unwrap_err().to_string();
    assert!(err.contains("could not upload"), "{err}");
    let old = f.state().releases[0]["id"].clone();
    assert_eq!(f.state().releases[0]["draft"], true);

    let list = std::fs::read_to_string(&options.files).unwrap();
    f.options.files = Some(f.write("files.txt", &list));
    let err = f.publish().await.unwrap_err().to_string();
    assert!(err.contains("is missing"), "{err}");

    f.state().upload_limit = None;
    f.state().writes.clear();
    run(&f, &options).await.unwrap();
    let state = f.state();
    assert_eq!(state.writes[0], format!("DELETE /releases/{old}"));
    assert_eq!(state.releases.len(), 1);
    assert_eq!(state.releases[0]["assets"].as_array().unwrap().len(), 3);
}

#[tokio::test]
async fn running_twice_leaves_one_draft_and_keeps_other_releases() {
    let (f, options) = fixture().await;
    let other = json!({"id": 1, "tag_name": "v1.2.0", "draft": true, "target_commitish": "main",
        "html_url": "x", "assets": []});
    f.state().releases.push(other.clone());
    run(&f, &options).await.unwrap();
    run(&f, &options).await.unwrap();
    let state = f.state();
    assert_eq!(state.releases.len(), 2);
    assert_eq!(state.releases[0], other);
}

#[tokio::test]
async fn a_draft_whose_answer_got_lost_is_filled() {
    let (f, options) = fixture().await;
    f.state().lose_the_new_draft = true;
    run(&f, &options).await.unwrap();
    let state = f.state();
    assert_eq!(state.releases.len(), 1);
    assert_eq!(state.releases[0]["assets"].as_array().unwrap().len(), 3);
}

#[tokio::test]
async fn refuses_a_second_draft_that_appeared_meanwhile_and_keeps_it() {
    let (f, options) = fixture().await;
    f.state().add_a_draft_meanwhile = true;
    let err = run(&f, &options).await.unwrap_err().to_string();
    assert!(err.contains("another release for v1.1.0"), "{err}");
    assert!(f.state().releases.iter().any(|r| r["id"] == 999));
}

#[tokio::test]
async fn refuses_a_draft_that_was_renamed_meanwhile() {
    let (f, options) = fixture().await;
    f.state().rename_meanwhile = true;
    let err = run(&f, &options).await.unwrap_err().to_string();
    assert!(err.contains("isn't a draft for v1.1.0"), "{err}");
}

#[tokio::test]
async fn an_upload_that_broke_off_is_repeated() {
    let (f, options) = fixture().await;
    f.state().broken_uploads = 1;
    run(&f, &options).await.unwrap();
    let state = f.state();
    let assets = state.releases[0]["assets"].as_array().unwrap();
    assert_eq!(assets.len(), 3);
    assert!(assets.iter().all(|a| a["state"] == "uploaded"));
}

#[tokio::test]
async fn notices_files_that_changed_on_the_way() {
    let (f, options) = fixture().await;
    f.state().damage_uploads = true;
    let err = run(&f, &options).await.unwrap_err().to_string();
    assert!(err.contains("has the checksum"), "{err}");
}

#[tokio::test]
async fn refuses_a_folder_that_is_not_exactly_the_list() {
    let (f, options) = fixture().await;
    f.write("dist/extra", "x");
    refuses(&f, &options, "extra isn't in the list").await;
    std::fs::remove_file(f.dir.path().join("dist/extra")).unwrap();
    f.write("dist/tool.bash", "changed");
    refuses(&f, &options, "tool.bash has the checksum").await;
    f.write("dist/tool.bash", "");
    refuses(&f, &options, "tool.bash is empty").await;
    std::fs::remove_file(f.dir.path().join("dist/tool.bash")).unwrap();
    refuses(&f, &options, "tool.bash is missing").await;
    std::os::unix::fs::symlink("/etc/hostname", f.dir.path().join("dist/tool.bash")).unwrap();
    refuses(&f, &options, "tool.bash isn't a file").await;
}

#[tokio::test]
async fn refuses_a_wrong_packslip() {
    let (f, mut options) = fixture().await;
    options.signer = Some(".github/workflows/other.yml@refs/heads/main".into());
    refuses(&f, &options, "identity mismatch").await;
    options.signer = Some(SIGNER.into());
    let bundle = f.packslip_for(&"a".repeat(40), b"archive");
    std::fs::write(options.packslip.as_ref().unwrap(), bundle).unwrap();
    refuses(&f, &options, "is for the commit").await;
    options.packslip = None;
    refuses(&f, &options, "there is no packslip").await;
}

#[tokio::test]
async fn refuses_when_the_branch_or_the_tag_is_somewhere_else() {
    let (f, options) = fixture().await;
    f.state().branch = Some("b".repeat(40));
    refuses(&f, &options, "release/1.1.0 is now at").await;
    f.state().branch = Some(f.commit.clone());
    f.state().tags.insert("v1.1.0".into(), f.commit.clone());
    refuses(&f, &options, "the tag v1.1.0 exists").await;
}
