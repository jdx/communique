use serde_json::json;
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

use super::*;

async fn api(token: &str) -> (MockServer, GitHubClient) {
    let server = MockServer::start().await;
    let api = GitHubClient::with_base_url(token.into(), "o/r", server.uri()).unwrap();
    (server, api)
}

async fn release(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path("/repos/o/r/releases/tags/v1.0.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": 7})))
        .mount(server)
        .await;
}

#[tokio::test]
async fn all_pages_are_read_without_a_token() {
    let (server, api) = api("").await;
    release(&server).await;
    for (page, count) in [("1", PAGE), ("2", 1)] {
        let assets: Vec<_> = (0..count)
            .map(|i| json!({"name": format!("file-{page}-{i}")}))
            .collect();
        Mock::given(path("/repos/o/r/releases/7/assets"))
            .and(query_param("page", page))
            .respond_with(ResponseTemplate::new(200).set_body_json(assets))
            .mount(&server)
            .await;
    }
    let names = assets(&api, "v1.0.0").await.unwrap();
    assert_eq!(names.len(), PAGE + 1);
    let requests: Vec<Request> = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 3);
    for request in requests {
        assert_eq!(request.method.as_str(), "GET");
        assert!(!request.headers.contains_key("authorization"));
    }
}

#[tokio::test]
async fn a_missing_release_is_named() {
    let (server, api) = api("token").await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(404).set_body_json(json!({"message": "Not Found"})))
        .mount(&server)
        .await;
    let error = assets(&api, "v9").await.unwrap_err().to_string();
    assert!(error.contains("o/r has no published release v9"), "{error}");
}

#[tokio::test]
async fn a_failure_is_not_an_empty_release() {
    let (server, api) = api("token").await;
    release(&server).await;
    Mock::given(path("/repos/o/r/releases/7/assets"))
        .respond_with(ResponseTemplate::new(403).set_body_json(json!({"message": "rate limit"})))
        .mount(&server)
        .await;
    let error = assets(&api, "v1.0.0").await.unwrap_err().to_string();
    assert!(error.contains("rate limit"), "{error}");
    assert!(error.contains("GITHUB_TOKEN"), "{error}");
}

#[tokio::test]
async fn the_commit_is_the_one_of_the_earlier_tag() {
    let (server, api) = api("").await;
    Mock::given(path("/repos/o/r/commits/tags/sub/v1.0.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"sha": "abc"})))
        .mount(&server)
        .await;
    let repo = crate::test_helpers::TempRepo::new();
    repo.write_file("first", "");
    repo.commit("feat: first");
    repo.tag("v0.9.0");
    repo.write_file("second", "");
    repo.commit("feat: second");
    let local = commit(&api, repo.path(), "v0.9.0").await.unwrap();
    assert_eq!(
        local,
        crate::git::verify_ref(repo.path(), "HEAD~1").unwrap()
    );
    let remote = commit(&api, repo.path(), "sub/v1.0.0").await.unwrap();
    assert_eq!(remote, "abc");
    assert!(commit(&api, repo.path(), "v7").await.is_err());
}
