use serde_json::json;
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::*;
use crate::test_helpers::TempRepo;

#[test]
fn only_the_settings_of_the_review_are_read() {
    let settings = ReviewConfig::read(
        "[defaults]\nclaude = [\"subscription\"]\nbase_url = \"https://example.com\"\n\
         [release]\nformat = 99\n[review]\nmax_cost = 2.5",
    )
    .unwrap();
    assert_eq!(settings.max_cost, Some(2.5));
    assert_eq!(settings.claude, Some("subscription".parse().unwrap()));
    assert!(ReviewConfig::read("[review]\nmax_costs = 1").is_err());
    let refused = |text: &str| ReviewConfig::read(text).unwrap().validate().is_err();
    assert!(refused("[review]\nmax_cost = 0"));
    assert!(refused("[review]\nmodel = \"gpt-5\""));
}

#[tokio::test]
async fn the_start_is_the_newest_published_release_on_another_commit() {
    let temp = TempRepo::new();
    let repo = Repo::new(temp.path());
    let mut commits = Vec::new();
    for name in ["one", "two", "three"] {
        temp.write_file("file", name);
        temp.commit(name);
        commits.push(repo.commit("HEAD").unwrap());
    }
    // Only pushed as a tag, so it isn't where a review starts.
    temp.tag("v9.0.0");
    let server = MockServer::start().await;
    let release = |tag: &str, day: u32, draft: bool, prerelease: bool| {
        json!({ "tag_name": tag, "draft": draft, "prerelease": prerelease,
            "published_at": format!("2026-01-{day:02}T00:00:00Z"), "immutable": tag == "v1" })
    };
    Mock::given(path("/repos/o/r/releases"))
        .and(query_param("page", "1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            release("draft", 9, true, false),
            release("beta", 8, false, true),
        ])))
        .mount(&server)
        .await;
    Mock::given(path("/repos/o/r/releases"))
        .and(query_param("page", "2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            release("v1", 1, false, false),
            release("v3", 3, false, false),
            release("v2", 2, false, false),
        ])))
        .mount(&server)
        .await;
    for (tag, commit) in [("v1", 0), ("v2", 1), ("v3", 2)] {
        Mock::given(method("GET"))
            .and(path(format!("/repos/o/r/commits/refs%2Ftags%2F{tag}")))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({ "sha": commits[commit] })),
            )
            .mount(&server)
            .await;
    }
    let client = GitHubClient::with_base_url(String::new(), "o/r", server.uri()).unwrap();
    let found = newest_release(&client, &repo, &commits[2]).await.unwrap();
    let found = found.unwrap();
    assert_eq!(
        (found.name, found.commit, found.movable.is_some()),
        ("v2".into(), commits[1].clone(), true)
    );
}

#[test]
fn a_dependency_only_counts_when_all_of_it_was_read() {
    let item = |name: &str, group| changes::Item {
        name: name.into(),
        group,
        note: String::new(),
        text: String::new(),
        lines: 0,
    };
    let reading = |name: &str, items, incomplete| crates::Reading {
        package: Package {
            name: name.into(),
            version: "1.0.0".into(),
            checksum: String::new(),
        },
        name: format!("crate {name}"),
        items,
        incomplete,
    };
    let material = Material {
        items: vec![
            item("main.rs", Group::Code),
            item("crate a: x", Group::Package),
            item("crate b: x", Group::Package),
            item("crate b: y", Group::Package),
            item("crate c: x", Group::Package),
        ],
        packages: vec![
            reading("a", 1..2, false),
            reading("b", 2..4, false),
            reading("c", 4..5, true),
        ],
        ..Material::default()
    };
    let missing = [None, None, None, Some("over the cost limit".into()), None];
    let tally = Tally::new(&material, &missing);
    assert_eq!(tally.files, 1);
    assert_eq!(tally.read, ["main.rs", "crate a"]);
    assert_eq!(tally.unread, ["crate b: y (over the cost limit)"]);
    assert_eq!(tally.packages.len(), 1);
}

#[test]
fn a_dry_run_gives_no_reasons() {
    let material = Material {
        unread: vec![
            "image (1).png (not text)".into(),
            "crate left 1.0.0 (wrong checksum)".into(),
        ],
        ..Default::default()
    };
    let shown = plan("claude-opus-5-6", &material);
    assert!(
        shown.ends_with("\nWould not read image (1).png\nWould not read crate left 1.0.0"),
        "{shown}"
    );
}
