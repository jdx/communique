//! Runs communique with a stand-in for the `claude` program, which talks to
//! communique's MCP server the way the real one does.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::Duration;

use serde_json::{Value, json};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const FAKE_CLAUDE: &str = r##"#!/usr/bin/env python3
import json, os, subprocess, sys, time

here = os.path.dirname(os.path.abspath(__file__))
scenario = open(here + "/scenario").read()
if sys.argv[1:] == ["auth", "status"]:
    print(json.dumps({"authMethod": "api_key" if scenario == "console" else "claude.ai"}))
    sys.exit()

def emit(**event):
    print(json.dumps(event), flush=True)

def finish(text, failed=False, **error):
    emit(type="assistant", **error)
    emit(type="result", subtype="success", is_error=failed, result=text,
         usage={"input_tokens": 7, "output_tokens": 5})
    sys.exit(int(failed))

if scenario == "unread-prompt":
    emit(type="system", subtype="init", apiKeySource="user")
    time.sleep(60)

record = {"args": sys.argv[1:], "env": dict(os.environ), "cwd": os.listdir("."), "prompt": sys.stdin.read()}
emit(type="system", subtype="init", apiKeySource="none")
if scenario == "plan-limit":
    emit(type="rate_limit_event", rate_limit_info={"status": "rejected"})
    finish("You've hit your weekly limit · resets Mon 12:00am", True, error="rate_limit")
if scenario == "plan-limit-without-result":
    emit(type="rate_limit_event", rate_limit_info={"status": "rejected"})
    sys.exit(1)
if scenario == "plan-limit-on-stderr":
    sys.exit("You've hit your session limit · resets 3pm")
if scenario == "no-notes":
    print("a warning", file=sys.stderr)
    finish("")
if scenario == "crash":
    sys.exit("Segmentation fault")
if scenario == "short-limit":
    finish("API Error: Server is temporarily limiting requests", True, error="rate_limit")
if scenario == "signed-out":
    finish("Not logged in · Please run /login", True, error="authentication_failed")
if scenario == "extra-usage":
    emit(type="rate_limit_event", rate_limit_info={"status": "rejected", "isUsingOverage": True})

config = json.load(open(sys.argv[sys.argv.index("--mcp-config") + 1]))["mcpServers"]["communique"]
server = subprocess.Popen([config["command"], *config["args"]], stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, text=True, env={**os.environ, **config["env"]})

def request(method, **params):
    message = {"jsonrpc": "2.0", "id": 1, "method": method, "params": params}
    server.stdin.write(json.dumps(message) + "\n")
    server.stdin.flush()
    return json.loads(server.stdout.readline())

if scenario in ("broken-link", "uncorrected-link"):
    def submit(body):
        return request("tools/call", name="submit_release_notes",
                       arguments={"release_title": 5, "release_body": body})["result"]
    link = os.environ["TEST_BROKEN_LINK"]
    if scenario == "uncorrected-link":
        for _ in range(3):
            submit("See " + link)
        finish("# Notes\n\nSee " + link)
    record["answers"] = [submit("See " + link) for _ in range(3)] + [submit("Without the link")]
    json.dump(record, open(here + "/record", "w"))
    finish("Done")

record["unknown"] = request("server/discover")
request("initialize", protocolVersion="2025-06-18")
record["tools"] = [t["name"] for t in request("tools/list")["result"]["tools"]]
record["file"] = request("tools/call", name="read_file", arguments={"path": "file"})
record["outside"] = request("tools/call", name="read_file", arguments={"path": "../../etc/passwd"})
record["malformed"] = request("tools/call", name="submit_release_notes", arguments={"release_title": ""})
record["accepted"] = request("tools/call", name="submit_release_notes",
                             arguments={"release_title": "From claude", "release_body": "Subscription notes"})
json.dump(record, open(here + "/record", "w"))
finish("Done")
"##;

struct Setup {
    _dir: tempfile::TempDir,
    repo: PathBuf,
    bin: PathBuf,
}

impl Setup {
    fn new(scenario: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let (repo, bin) = (dir.path().join("repo"), dir.path().join("bin"));
        std::fs::create_dir(&repo).unwrap();
        std::fs::create_dir(&bin).unwrap();
        let claude = bin.join("claude");
        std::fs::write(&claude, FAKE_CLAUDE).unwrap();
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(bin.join("scenario"), scenario).unwrap();

        let git = |args: &[&str]| {
            let status = Command::new("git").args(args).current_dir(&repo).output();
            assert!(status.unwrap().status.success(), "git {args:?}");
        };
        git(&["init"]);
        git(&["config", "user.name", "Test"]);
        git(&["config", "user.email", "test@example.com"]);
        for (content, tag) in [("old", "v1.0.0"), ("new", "v2.0.0")] {
            std::fs::write(repo.join("file"), content).unwrap();
            git(&["add", "."]);
            git(&["commit", "-m", content]);
            git(&["tag", tag]);
        }
        Self {
            _dir: dir,
            repo,
            bin,
        }
    }

    async fn generate(&self, order: &str, api: &MockServer) -> Output {
        self.generate_with(&["--dry-run"], order, api).await
    }

    async fn generate_with(&self, args: &[&str], order: &str, api: &MockServer) -> Output {
        let path = std::env::join_paths(
            std::iter::once(self.bin.clone())
                .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
        )
        .unwrap();
        let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_communique"));
        command
            .args(["generate", "v2.0.0", "v1.0.0"])
            .args(args)
            .args(["--repo", "owner/repo", "--base-url", &api.uri()])
            .current_dir(&self.repo)
            .env("PATH", path)
            .env("COMMUNIQUE_CLAUDE", order)
            .env("ANTHROPIC_API_KEY", "test-key")
            .env("CLAUDE_CODE_USE_BEDROCK", "1")
            .env("TEST_BROKEN_LINK", format!("{}/missing", api.uri()))
            .env_remove("GITHUB_TOKEN");
        command.output().await.unwrap()
    }

    fn record(&self) -> Value {
        let record = std::fs::read_to_string(self.bin.join("record")).unwrap();
        serde_json::from_str(&record).unwrap()
    }

    fn claude_wrote_notes(&self) -> bool {
        Path::exists(&self.bin.join("record"))
    }
}

async fn api(status: u16, body: Value) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .respond_with(ResponseTemplate::new(status).set_body_json(body))
        .mount(&server)
        .await;
    server
}

async fn working_api() -> MockServer {
    api(
        200,
        json!({
            "content": [{ "type": "tool_use", "id": "1", "name": "submit_release_notes", "input": {
                "release_title": "From the API", "release_body": "API notes"
            }}],
            "stop_reason": "tool_use",
            "usage": { "input_tokens": 1, "output_tokens": 1 },
        }),
    )
    .await
}

async fn requests(api: &MockServer) -> usize {
    api.received_requests().await.unwrap().len()
}

fn text(output: &Output) -> (String, String) {
    (
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

#[tokio::test]
async fn subscription_uses_communiques_tools_and_no_api_credentials() {
    let (setup, api) = (Setup::new("works"), working_api().await);
    let output = setup.generate("subscription,api", &api).await;
    let (stdout, stderr) = text(&output);
    assert!(output.status.success(), "{stderr}");
    assert!(stdout.contains("# v2.0.0: From claude"), "{stdout}");
    assert!(stderr.contains("Generated with the Claude subscription"));
    assert!(stderr.contains("7 input + 5 output"), "{stderr}");
    assert_eq!(requests(&api).await, 0);

    let record = setup.record();
    let env = record["env"].as_object().unwrap();
    for name in ["ANTHROPIC_API_KEY", "CLAUDE_CODE_USE_BEDROCK"] {
        assert!(!env.contains_key(name), "{name}");
    }
    assert_eq!(record["cwd"], json!([]));
    assert!(record["prompt"].as_str().unwrap().contains("v2.0.0"));
    let args = record["args"].as_array().unwrap();
    let tools = args.iter().position(|a| a == "--tools").unwrap();
    assert_eq!(args[tools + 1], "");

    assert_eq!(record["unknown"]["error"]["code"], -32601);
    assert!(record["tools"].as_array().unwrap().contains(&json!("grep")));
    let file = record["file"]["result"]["content"][0]["text"].as_str();
    assert!(file.unwrap().contains("new"));
    assert_eq!(record["outside"]["result"]["isError"], true);
    assert_eq!(record["malformed"]["result"]["isError"], true);
    assert_eq!(record["accepted"]["result"]["isError"], false);
}

#[tokio::test]
async fn api_takes_over_when_the_plan_is_used_up() {
    for scenario in [
        "plan-limit",
        "plan-limit-without-result",
        "plan-limit-on-stderr",
        "extra-usage",
    ] {
        let (setup, api) = (Setup::new(scenario), working_api().await);
        let output = setup.generate("subscription,api", &api).await;
        let (stdout, stderr) = text(&output);
        assert!(output.status.success(), "{scenario}: {stderr}");
        assert!(stdout.contains("From the API"), "{scenario}: {stdout}");
        assert!(stderr.contains("Generated with the Claude API"), "{stderr}");
    }
}

#[tokio::test]
async fn subscription_takes_over_when_the_api_budget_is_used_up() {
    let spend_cap = json!({ "type": "error", "error": {
        "type": "invalid_request_error",
        "message": "You have reached your specified API usage limits.",
    }});
    // Paid extra usage is fine here: nothing comes after the subscription.
    for scenario in ["works", "extra-usage"] {
        let (setup, api) = (Setup::new(scenario), api(400, spend_cap.clone()).await);
        let output = setup.generate("api,subscription", &api).await;
        let (stdout, stderr) = text(&output);
        assert!(output.status.success(), "{scenario}: {stderr}");
        assert!(stdout.contains("From claude"), "{scenario}: {stdout}");
    }
}

#[tokio::test]
async fn monthly_cap_is_not_retried() {
    let cap = json!({ "type": "error", "error": {
        "type": "rate_limit_error",
        "message": "You have reached your API usage limits: ...",
        "details": { "error_code": "enforced_spend_limit_reached" },
    }});
    let (setup, api) = (Setup::new("works"), api(429, cap).await);
    let output = setup.generate("api,subscription", &api).await;
    let (stdout, stderr) = text(&output);
    assert!(output.status.success(), "{stderr}");
    assert!(stdout.contains("From claude"), "{stdout}");
    assert_eq!(requests(&api).await, 1);
}

#[tokio::test]
async fn other_failures_do_not_switch() {
    for (scenario, message) in [
        ("short-limit", "temporarily limiting"),
        ("no-notes", "without submitting release notes"),
        ("crash", "Segmentation fault"),
        ("signed-out", "Not logged in"),
        ("console", "signed in with api_key"),
    ] {
        let (setup, api) = (Setup::new(scenario), working_api().await);
        let output = setup.generate("subscription,api", &api).await;
        let (_, stderr) = text(&output);
        assert!(!output.status.success(), "{scenario}");
        assert!(stderr.contains(message), "{scenario}: {stderr}");
        assert_eq!(requests(&api).await, 0, "{scenario}");
    }

    let invalid_key = json!({ "error": { "type": "authentication_error", "message": "no" } });
    let (setup, api) = (Setup::new("works"), api(401, invalid_key).await);
    let output = setup.generate("api,subscription", &api).await;
    assert!(!output.status.success());
    assert!(!setup.claude_wrote_notes());
}

#[tokio::test]
async fn unread_prompt_does_not_keep_the_run_open() {
    let (setup, api) = (Setup::new("unread-prompt"), working_api().await);
    // More than fits into a pipe.
    let instructions = "word ".repeat(100_000);
    let config = format!("context = \"{instructions}\"\n");
    std::fs::write(setup.repo.join("communique.toml"), config).unwrap();
    let run = setup.generate("subscription", &api);
    let output = tokio::time::timeout(Duration::from_secs(30), run).await;
    let (_, stderr) = text(&output.expect("still writing the prompt"));
    assert!(stderr.contains("would use an API key"), "{stderr}");
}

#[tokio::test]
async fn links_in_salvaged_notes_are_checked() {
    let (setup, api) = (Setup::new("broken-link"), working_api().await);
    let output = setup.generate_with(&[], "subscription", &api).await;
    let (stdout, stderr) = text(&output);
    assert!(output.status.success(), "{stderr}");
    assert!(stdout.contains("Without the link"), "{stdout}");

    let answers = &setup.record()["answers"];
    let third = answers[2]["content"][0]["text"].as_str().unwrap();
    assert!(third.contains("links are broken"), "{third}");
    assert_eq!(answers[2]["isError"], true);
    assert_eq!(answers[3]["isError"], false);
}

#[tokio::test]
async fn text_does_not_replace_rejected_notes() {
    let (setup, api) = (Setup::new("uncorrected-link"), working_api().await);
    let output = setup.generate_with(&[], "subscription", &api).await;
    let (stdout, stderr) = text(&output);
    assert!(!output.status.success(), "{stdout}");
    assert!(stderr.contains("without correcting"), "{stderr}");
}

#[tokio::test]
async fn each_way_can_be_the_only_one() {
    let (setup, server) = (Setup::new("plan-limit"), working_api().await);
    let output = setup.generate("subscription", &server).await;
    assert!(!output.status.success());
    assert!(text(&output).1.contains("weekly limit"));
    assert_eq!(requests(&server).await, 0);

    let used_up = json!({ "error": { "type": "billing_error", "message": "used up" } });
    let (setup, server) = (Setup::new("works"), api(402, used_up).await);
    let output = setup.generate("api", &server).await;
    assert!(!output.status.success());
    assert!(!setup.claude_wrote_notes());

    let output = setup.generate("api,api", &server).await;
    assert!(text(&output).1.contains("each once"), "{:?}", text(&output));
}
