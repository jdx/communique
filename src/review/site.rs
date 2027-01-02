//! Talks to the release site, which shows the report to the person who confirms
//! the release. `docs/guide/release-site.md` describes the requests.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use reqwest::{Method, Url};
use serde::Deserialize;
use serde_json::{Value, json};

use super::crates::Package;
use super::report::Report;
use super::text;
use crate::error::{Error, Result};
use crate::providers::anthropic_auth::fetch_github_token;
use crate::retry::{RetryConfig, retry_request_with_config};

const MAX_BODY: usize = 1_000_000;
const MAX_NAMES: usize = 5000;
const MAX_NAME: usize = 900;
const MAX_PACKAGES: usize = 10_000;

pub struct Site {
    client: reqwest::Client,
    /// Without a path. It is also the audience of the tokens.
    origin: String,
    token_url: Url,
    token: String,
    /// Whether the site has said that it takes a verdict.
    takes_verdict: AtomicBool,
}

/// What the site knows about a commit.
#[derive(Debug, Deserialize)]
pub struct Release {
    pub base: Option<ReleaseBase>,
    /// Dependencies that nobody has vetted yet.
    pub packages: BTreeSet<Package>,
    /// Whether the site could read all lock files. Only then a package that is
    /// missing in the list is vetted.
    #[serde(default)]
    pub complete: bool,
    /// Whether a report can have a verdict. Older sites refuse the whole report then.
    #[serde(default)]
    verdict: bool,
}

#[derive(Debug, Deserialize)]
pub struct ReleaseBase {
    pub name: String,
    pub commit: String,
    /// `confirmed` by a person, or only `published` on GitHub.
    pub kind: Option<String>,
}

impl Site {
    pub fn new(address: &str, lookup: impl Fn(&str) -> Option<String>) -> Result<Self> {
        let refused = |reason: &str| Error::Config(format!("--site {address}: {reason}"));
        let url = Url::parse(address).map_err(|_| refused("not a valid address"))?;
        let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1"));
        if url.scheme() != "https" && !(local && url.scheme() == "http") {
            return Err(refused("the address has to start with https://"));
        }
        let origin = url.origin().ascii_serialization();
        if url.as_str() != format!("{origin}/") {
            return Err(refused("pass only the address, without a path"));
        }
        let find = |name: &str| lookup(name).filter(|value| !value.is_empty());
        let (Some(token_url), Some(token)) = (
            find("ACTIONS_ID_TOKEN_REQUEST_URL"),
            find("ACTIONS_ID_TOKEN_REQUEST_TOKEN"),
        ) else {
            return Err(refused(
                "only a GitHub Actions job with the permission `id-token: write` can sign in there",
            ));
        };
        let mut token_url = Url::parse(&token_url)
            .map_err(|_| refused("ACTIONS_ID_TOKEN_REQUEST_URL isn't a valid address"))?;
        token_url.query_pairs_mut().append_pair("audience", &origin);
        let client = reqwest::Client::builder()
            .user_agent("communique")
            .timeout(Duration::from_secs(60))
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        Ok(Self {
            client,
            origin,
            token_url,
            token,
            takes_verdict: AtomicBool::new(false),
        })
    }

    async fn request(&self, method: Method, path: &str, body: Option<Vec<u8>>) -> Result<Value> {
        // Valid for a few minutes, so each request gets its own.
        let token = fetch_github_token(&self.client, self.token_url.clone(), &self.token).await?;
        let url = format!("{}/api/v1/{path}", self.origin);
        let config = RetryConfig {
            max_retries: 4,
            ..RetryConfig::default()
        };
        let resp = retry_request_with_config("the release site", &config, || {
            let request = self
                .client
                .request(method.clone(), &url)
                .bearer_auth(&token);
            match &body {
                Some(body) => request
                    .header("content-type", "application/json")
                    .body(body.clone()),
                None => request,
            }
            .send()
        })
        .await?;
        let status = resp.status();
        let answer = resp.bytes().await?;
        let answer: Value = serde_json::from_slice(&answer).unwrap_or_default();
        if !status.is_success() {
            let reason = answer["error"].as_str().unwrap_or("no reason given");
            return Err(Error::Site(format!("{status}: {}", text::name(reason))));
        }
        Ok(answer)
    }

    pub async fn release(&self, commit: &str) -> Result<Release> {
        let answer = self
            .request(Method::GET, &format!("releases/{commit}"), None)
            .await?;
        let release: Release = serde_json::from_value(answer)
            .map_err(|_| Error::Site("it answered something unexpected".into()))?;
        self.takes_verdict.store(release.verdict, Ordering::Relaxed);
        Ok(release)
    }

    /// Says that the review has begun.
    pub async fn running(&self, commit: &str) -> Result<()> {
        self.state(commit, "running", None).await
    }

    /// Says that the review ended before it had a report.
    pub async fn failed(&self, commit: &str, reason: &str) -> Result<()> {
        self.state(commit, "failed", Some(reason)).await
    }

    async fn state(&self, commit: &str, state: &str, summary: Option<&str>) -> Result<()> {
        let mut body = json!({ "kind": "review", "commit": commit, "state": state });
        if let Some(summary) = summary {
            body["summary"] = json!(short(&text::visible(summary), 10_000));
        }
        self.report(body.to_string().into_bytes()).await
    }

    pub async fn send(&self, report: &Report) -> Result<()> {
        let mut report = report.clone();
        if !self.takes_verdict.load(Ordering::Relaxed) {
            report.verdict = None;
        }
        self.report(fit(&report, MAX_BODY)?).await
    }

    async fn report(&self, body: Vec<u8>) -> Result<()> {
        self.request(Method::POST, "reports", Some(body)).await?;
        Ok(())
    }
}

fn short(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.into();
    }
    format!("{}…", &text[..text.floor_char_boundary(max)])
}

/// So many of the names, and how many others there are.
fn keep(names: &[String], max: usize) -> Vec<String> {
    let kept = if names.len() > max {
        max - 1
    } else {
        names.len()
    };
    let mut list: Vec<_> = names[..kept].iter().map(|n| short(n, MAX_NAME)).collect();
    if kept < names.len() {
        list.push(format!("and {} more", names.len() - kept));
    }
    list
}

/// The report within the limits of the site. What matters least goes first.
fn fit(all: &Report, max: usize) -> Result<Vec<u8>> {
    let mut report = all.clone();
    for finding in &mut report.findings {
        finding.path = finding.path.as_deref().map(|path| short(path, MAX_NAME));
    }
    report.read = keep(&all.read, MAX_NAMES);
    report.unread = keep(&all.unread, MAX_NAMES);
    report.packages.truncate(MAX_PACKAGES);
    let mut text = 2000;
    loop {
        let body = serde_json::to_vec(&report)?;
        if body.len() <= max {
            return Ok(body);
        }
        if report.read.len() > 10 {
            report.read = keep(&all.read, report.read.len() / 2);
        } else if report.unread.len() > 1000 {
            report.unread = keep(&all.unread, report.unread.len() / 2);
        } else if text >= 250 {
            for finding in &mut report.findings {
                finding.text = short(&finding.text, text);
            }
            text /= 2;
        } else if !report.packages.is_empty() {
            // They then count as not vetted, and the next review reads them again.
            report.packages.truncate(report.packages.len() / 2);
        } else if report.unread.len() > 10 {
            report.unread = keep(&all.unread, report.unread.len() / 2);
        } else {
            return Err(Error::Site("the report is too long for it".into()));
        }
    }
}

#[cfg(test)]
mod tests {
    use wiremock::matchers::{body_partial_json, header, method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::super::report::{Finding, Severity, State};
    use super::*;

    fn site(address: &str, runner: &str) -> Result<Site> {
        let url = format!("{runner}/token?api-version=2");
        Site::new(address, |name| {
            Some(match name {
                "ACTIONS_ID_TOKEN_REQUEST_URL" => url.clone(),
                _ => "runner".into(),
            })
        })
    }

    fn report() -> Report {
        Report {
            kind: "review",
            commit: "1".repeat(40),
            state: State::Done,
            summary: "Read one file.".into(),
            verdict: None,
            findings: vec![],
            read: vec![],
            unread: vec![],
            packages: vec![],
        }
    }

    #[test]
    fn only_a_safe_address_gets_a_token() {
        for bad in [
            "http://releases.example.org",
            "releases.example.org",
            "https://releases.example.org/path",
            "https://user@releases.example.org",
            "https://releases.example.org/?a",
        ] {
            assert!(site(bad, "http://localhost").is_err(), "{bad}");
        }
        for good in [
            "https://releases.example.org",
            "https://releases.example.org/",
        ] {
            let site = site(good, "http://localhost").unwrap();
            assert_eq!(site.origin, "https://releases.example.org");
        }
        let none = Site::new("https://releases.example.org", |_| None);
        assert!(none.err().unwrap().to_string().contains("id-token: write"));
    }

    #[tokio::test]
    async fn requests_have_a_token_for_the_site() {
        let server = MockServer::start().await;
        Mock::given(path("/token"))
            .and(query_param("audience", server.uri()))
            .and(query_param("api-version", "2"))
            .and(header("authorization", "Bearer runner"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "value": "job" })))
            .expect(3)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/api/v1/releases/abc"))
            .and(header("authorization", "Bearer job"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "name": "1.2.3",
                "commit": "abc",
                "base": null,
                "packages": [{ "name": "a", "version": "1.0.0", "checksum": "00" }],
            })))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/api/v1/reports"))
            .and(header("authorization", "Bearer job"))
            .and(body_partial_json(json!({ "state": "running" })))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .respond_with(
                ResponseTemplate::new(403).set_body_json(json!({ "error": "not this\njob" })),
            )
            .mount(&server)
            .await;

        let site = site(&server.uri(), &server.uri()).unwrap();
        let release = site.release("abc").await.unwrap();
        assert!(release.base.is_none());
        assert!(!release.complete, "older sites don't say it");
        assert_eq!(release.packages.first().unwrap().name, "a");
        site.running("abc").await.unwrap();
        let refused = site.send(&report()).await.unwrap_err().to_string();
        assert!(refused.contains("403") && refused.contains("not this<U+000A>job"));
    }

    #[test]
    fn a_long_report_keeps_what_matters() {
        let mut report = report();
        report.read = vec!["r".repeat(3000); 6000];
        report.unread = vec!["u".repeat(100); 900];
        report.findings = vec![
            Finding {
                severity: Severity::High,
                path: Some("p".repeat(2000)),
                line: Some(1),
                text: "ü".repeat(2000),
            };
            200
        ];
        let body = fit(&report, 500_000).unwrap();
        assert!(body.len() <= 500_000);
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["findings"].as_array().unwrap().len(), 200);
        assert_eq!(body["unread"].as_array().unwrap().len(), 900);
        let read = body["read"].as_array().unwrap();
        let more = format!("and {} more", 6000 - (read.len() - 1));
        assert_eq!(read.last().unwrap(), &json!(more));
    }
}
