//! Generates the notes with the official `claude` program, so that they count
//! against a Claude subscription instead of API billing.
//!
//! `claude` runs the agent loop itself. It gets no built-in tools, only
//! communique's own ones, which this process serves over MCP. `claude` starts
//! MCP servers as child processes, so it is given `communique mcp-relay`, which
//! passes messages on to this process. That keeps the forge token, the tool
//! results and the submitted notes here.

mod question;

use std::cell::RefCell;
use std::ffi::OsString;
use std::io::{Read, Seek, Write};
use std::path::Path;
use std::process::Stdio;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use clx::progress::ProgressJob;
use log::{debug, info};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;

use crate::agent::{self, MAX_ITERATIONS, MAX_MALFORMED_SUBMISSIONS};
use crate::error::{Error, Result};
use crate::forge::ForgeClient;
use crate::llm::{StopReason, ToolDefinition, Usage};
use crate::output::{self, ParsedOutput};
use crate::tools;

const SERVER: &str = "communique";
const RELAY_ADDRESS: &str = "COMMUNIQUE_MCP_ADDRESS";
const RELAY_TOKEN: &str = "COMMUNIQUE_MCP_TOKEN";
/// How long `claude` may stay silent. A long answer can take minutes.
const SILENCE_LIMIT: Duration = Duration::from_secs(15 * 60);
/// How long to wait for the token counts once the notes are there.
const FINISH_LIMIT: Duration = Duration::from_secs(30);

/// How long `claude` may stay silent before and after the notes are accepted.
struct SilenceLimits {
    before: Duration,
    after: Duration,
}

/// A way to pay for Claude.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, strum::Display, strum::EnumString)]
#[serde(rename_all = "lowercase")]
#[strum(serialize_all = "lowercase")]
pub enum Billing {
    /// The `claude` program with the user's Claude subscription.
    Subscription,
    /// The Claude API.
    Api,
}

impl Billing {
    pub fn description(self) -> &'static str {
        match self {
            Billing::Subscription => "Claude subscription",
            Billing::Api => "Claude API",
        }
    }
}

/// The ways to pay for Claude in the order to try them.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "Vec<Billing>")]
pub struct BillingOrder(Vec<Billing>);

impl BillingOrder {
    pub fn iter(&self) -> impl Iterator<Item = Billing> + '_ {
        self.0.iter().copied()
    }
}

impl TryFrom<Vec<Billing>> for BillingOrder {
    type Error = String;

    fn try_from(order: Vec<Billing>) -> std::result::Result<Self, String> {
        match order.as_slice() {
            [_] => Ok(Self(order)),
            [first, second] if first != second => Ok(Self(order)),
            _ => Err("claude must list \"subscription\", \"api\" or both, each once".into()),
        }
    }
}

impl FromStr for BillingOrder {
    type Err = String;

    fn from_str(value: &str) -> std::result::Result<Self, String> {
        value
            .split(',')
            .map(|name| {
                name.trim().parse().map_err(|_| {
                    format!("unknown value '{name}' (expected \"subscription\" or \"api\")")
                })
            })
            .collect::<std::result::Result<Vec<Billing>, String>>()?
            .try_into()
    }
}

#[derive(Debug, Clone)]
pub struct ClaudeProgram {
    pub command: OsString,
    pub model: String,
    pub max_tokens: u32,
}

pub struct ClaudeContext<'a> {
    pub system: &'a str,
    pub user_message: &'a str,
    pub tool_defs: Vec<ToolDefinition>,
    pub repo_root: &'a Path,
    pub forge: Option<&'a ForgeClient>,
    pub verify_links: bool,
    pub known_links: &'a [String],
    pub require_release_notes: bool,
    pub require_changelog: bool,
    /// Treat paid extra usage as a reached limit, because there is another way
    /// to pay after this one.
    pub stop_at_extra_usage: bool,
    pub job: &'a Arc<ProgressJob>,
}

impl ClaudeProgram {
    /// A command that can only use the user's own `claude` sign-in: without
    /// anything that would send requests to, or bill them to, something else.
    fn command(&self) -> tokio::process::Command {
        let mut command = tokio::process::Command::new(&self.command);
        for (name, _) in std::env::vars_os() {
            if is_removed_variable(&name.to_string_lossy()) {
                command.env_remove(name);
            }
        }
        command.kill_on_drop(true);
        command
    }

    fn start_error(&self, err: std::io::Error) -> Error {
        if err.kind() == std::io::ErrorKind::NotFound {
            Error::Llm(
                "the Claude subscription needs the `claude` program, which isn't installed or isn't on PATH: https://code.claude.com/docs/en/setup".into(),
            )
        } else {
            Error::Llm(format!("could not run `claude`: {err}"))
        }
    }

    /// Refuses any sign-in that isn't a subscription, such as a Console
    /// account, which would be billed as API usage.
    async fn check_sign_in(&self) -> Result<()> {
        let output = self
            .command()
            .args(["auth", "status"])
            .stdin(Stdio::null())
            .output();
        let output = tokio::time::timeout(Duration::from_secs(60), output)
            .await
            .map_err(|_| Error::Llm("`claude auth status` did not finish".into()))?
            .map_err(|e| self.start_error(e))?;
        let status: Value = serde_json::from_slice(&output.stdout).map_err(|_| {
            Error::Llm("could not read the output of `claude auth status`; update `claude`".into())
        })?;
        match status["authMethod"].as_str() {
            Some("claude.ai" | "oauth_token") => Ok(()),
            Some("none") | None => Err(Error::Llm(
                "`claude` isn't signed in to a Claude subscription; run `claude auth login`".into(),
            )),
            Some(other) => Err(Error::Llm(format!(
                "`claude` is signed in with {other}, not with a Claude subscription; run `claude auth login`"
            ))),
        }
    }

    pub async fn run(&self, ctx: ClaudeContext<'_>) -> Result<ParsedOutput> {
        self.check_sign_in().await?;

        // An empty working directory, so that no project instructions load.
        let work_dir = tempfile::tempdir()?;
        let files = tempfile::tempdir()?;
        let mut system = tempfile::NamedTempFile::new_in(&files)?;
        system.write_all(ctx.system.as_bytes())?;
        let mut stderr = tempfile::tempfile()?;

        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let token = random_token()?;
        // Temporary files are only readable by the user, unlike arguments.
        let mut mcp_config = tempfile::NamedTempFile::new_in(&files)?;
        mcp_config.write_all(
            json!({ "mcpServers": { SERVER: {
                "type": "stdio",
                "command": std::env::current_exe()?,
                "args": ["mcp-relay"],
                "env": {
                    RELAY_ADDRESS: listener.local_addr()?.to_string(),
                    RELAY_TOKEN: token,
                },
            }}})
            .to_string()
            .as_bytes(),
        )?;

        let mut child = self
            .command()
            .args(["--print", "--verbose", "--output-format", "stream-json"])
            .args(["--model", &self.model])
            .args(["--max-turns", &MAX_ITERATIONS.to_string()])
            .args(["--tools", "", "--setting-sources", ""])
            .args(["--strict-mcp-config", "--no-session-persistence"])
            .args(["--allowedTools", &format!("mcp__{SERVER}__*")])
            .arg("--mcp-config")
            .arg(mcp_config.path())
            .arg("--system-prompt-file")
            .arg(system.path())
            .env("CLAUDE_CODE_MAX_OUTPUT_TOKENS", self.max_tokens.to_string())
            .env("ENABLE_TOOL_SEARCH", "false")
            .current_dir(&work_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(stderr.try_clone()?)
            .spawn()
            .map_err(|e| self.start_error(e))?;
        let mut stdin = child.stdin.take().expect("stdin is piped");
        let stdout = child.stdout.take().expect("stdout is piped");

        let stop_at_extra_usage = ctx.stop_at_extra_usage;
        let user_message = ctx.user_message;
        let server = ToolServer::new(ctx);
        let session = async {
            let write = async {
                // An early exit shows in the events, so a closed pipe doesn't matter.
                let _ = stdin.write_all(user_message.as_bytes()).await;
                drop(stdin);
            };
            let limits = SilenceLimits {
                before: SILENCE_LIMIT,
                after: FINISH_LIMIT,
            };
            let read = read_events(
                BufReader::new(stdout),
                stop_at_extra_usage,
                limits,
                &server.accepted,
                || server.has_notes(),
            );
            tokio::pin!(write, read);
            // The events decide when the run is over, even if `claude` never
            // reads the whole prompt.
            tokio::select! {
                report = &mut read => report,
                () = &mut write => read.await,
            }
        };
        let mut report = tokio::select! {
            report = session => report?,
            err = server.serve(&listener, &token) => return Err(err),
        };
        drop(child);

        let submissions = server.submissions.into_inner();
        if let Some(mut parsed) = submissions.accepted {
            parsed.usage = report.usage;
            return Ok(parsed);
        }
        if !report.succeeded() && report.text.trim().is_empty() {
            stderr.rewind()?;
            let mut bytes = Vec::new();
            stderr.read_to_end(&mut bytes)?;
            let text = String::from_utf8_lossy(&bytes);
            let start = text.floor_char_boundary(text.len().saturating_sub(2000));
            report.text = text[start..].trim().to_string();
        }
        if let Some(reason) = report.limit() {
            return Err(Error::LimitReached(reason));
        }
        // After a rejected submission, the text is a remark or the same notes.
        if report.succeeded()
            && !submissions.rejected
            && let Some(parsed) = output::parse_text_fallback(&report.text)
        {
            log::warn!("model did not call submit_release_notes; falling back to text parsing");
            return Ok(ParsedOutput {
                usage: report.usage,
                ..parsed
            });
        }
        let uncorrected = submissions.rejected && report.succeeded();
        let mut reason = report.text;
        if uncorrected {
            reason = "it finished without correcting the release notes it submitted".into();
        } else if reason.trim().is_empty() {
            reason = "it finished without submitting release notes".into();
        }
        Err(Error::Llm(format!("`claude` failed: {reason}")))
    }
}

/// Variables that `claude` must not see. The `ANTHROPIC_` and
/// `CLAUDE_CODE_USE_` ones choose another account, endpoint or cloud provider;
/// it has no use for the other keys, and `CLAUDECODE` marks a nested session.
fn is_removed_variable(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    name.starts_with("ANTHROPIC_")
        || name.starts_with("CLAUDE_CODE_USE_")
        // With these, a job in GitHub Actions can sign in as its workflow.
        || name.starts_with("ACTIONS_")
        || matches!(
            name.as_str(),
            "CLAUDECODE" | "GITHUB_TOKEN" | "GH_TOKEN" | "GITLAB_TOKEN" | "OPENAI_API_KEY" | "LLM_API_KEY"
        )
}

fn random_token() -> Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| Error::Llm(format!("no random numbers: {e}")))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// What `claude` reported about the whole run.
#[derive(Debug, Default)]
struct Report {
    text: String,
    /// Whether the last event came, which says how the run ended.
    finished: bool,
    failed: bool,
    /// Category of the last failed model request, e.g. `rate_limit`.
    error: Option<String>,
    /// Whether the plan's limit was reached, per the last rate limit event.
    rejected: bool,
    extra_usage: bool,
    usage: Usage,
    /// The answer in the form of a schema, if one was asked for.
    structured: Option<Value>,
    stop_reason: Option<String>,
}

impl Report {
    fn succeeded(&self) -> bool {
        self.finished && !self.failed
    }

    /// The reason when a limit that waiting a moment doesn't lift was reached.
    /// An ordinary rate limit and a failed sign-in are not such limits.
    fn limit(&self) -> Option<String> {
        if self.extra_usage {
            return Some("the plan's included usage is used up".into());
        }
        if self.succeeded() {
            return None;
        }
        let known_message = (self.text.contains("You've hit your") && self.text.contains("limit"))
            || self.text.contains("Credit balance is too low");
        let reached = match self.error.as_deref() {
            Some("billing_error") => true,
            Some("rate_limit") => self.rejected || known_message,
            None => known_message || (self.rejected && !self.finished),
            Some(_) => false,
        };
        reached.then(|| match self.text.trim() {
            "" => "the plan's usage limit".into(),
            text => text.to_owned(),
        })
    }

    fn apply(&mut self, event: &Value) {
        match event["type"].as_str() {
            Some("rate_limit_event") => {
                let info = &event["rate_limit_info"];
                self.rejected = info["status"] == "rejected";
                self.extra_usage |= info["isUsingOverage"] == true;
            }
            Some("assistant") => {
                self.error = event["error"].as_str().map(str::to_owned);
            }
            Some("result") => {
                self.finished = true;
                self.failed = event["is_error"] == true || event["subtype"] != "success";
                self.text = match event["result"].as_str() {
                    Some(text) => text.to_owned(),
                    None if event["subtype"] == "error_max_turns" => {
                        format!("it did not finish within {MAX_ITERATIONS} turns")
                    }
                    None => event["errors"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join("\n"),
                };
                self.structured = event
                    .get("structured_output")
                    .filter(|value| !value.is_null())
                    .cloned();
                self.stop_reason = event["stop_reason"].as_str().map(str::to_owned);
                let count = |name: &str| event["usage"][name].as_u64().unwrap_or(0) as u32;
                self.usage = Usage {
                    input_tokens: count("input_tokens"),
                    output_tokens: count("output_tokens"),
                    cache_creation_input_tokens: count("cache_creation_input_tokens"),
                    cache_read_input_tokens: count("cache_read_input_tokens"),
                };
            }
            _ => {}
        }
    }
}

async fn read_events(
    stdout: impl tokio::io::AsyncBufRead + Unpin,
    stop_at_extra_usage: bool,
    limits: SilenceLimits,
    accepted: &Notify,
    has_notes: impl Fn() -> bool,
) -> Result<Report> {
    let mut report = Report::default();
    let mut lines = stdout.lines();
    loop {
        let limit = if has_notes() {
            limits.after
        } else {
            limits.before
        };
        let line = tokio::select! {
            line = tokio::time::timeout(limit, lines.next_line()) => line,
            // Start waiting again, with the shorter limit.
            () = accepted.notified() => continue,
        };
        let line = match line {
            Ok(line) => line?,
            Err(_) if has_notes() => None,
            Err(_) => return Err(Error::Llm("`claude` stopped responding".into())),
        };
        let Some(line) = line else { break };
        let Ok(event) = serde_json::from_str::<Value>(&line) else {
            debug!("claude: {line}");
            continue;
        };
        if event["type"] == "system"
            && event["subtype"] == "init"
            && let Some(source) = event["apiKeySource"].as_str()
            && source != "none"
        {
            return Err(Error::Llm(format!(
                "`claude` would use an API key ({source}) instead of a Claude subscription"
            )));
        }
        report.apply(&event);
        if !stop_at_extra_usage {
            report.extra_usage = false;
        }
        if event["type"] == "result" || (report.extra_usage && !has_notes()) {
            break;
        }
    }
    Ok(report)
}

/// The state of a submission across retries.
#[derive(Default)]
struct Submissions {
    accepted: Option<ParsedOutput>,
    malformed: Vec<String>,
    /// Whether `claude` was asked to submit again.
    rejected: bool,
}

struct ToolServer<'a> {
    ctx: ClaudeContext<'a>,
    cache: RefCell<tools::ToolCache>,
    submissions: RefCell<Submissions>,
    /// Signals that the notes are there.
    accepted: Notify,
}

impl<'a> ToolServer<'a> {
    fn new(ctx: ClaudeContext<'a>) -> Self {
        Self {
            ctx,
            cache: RefCell::default(),
            submissions: RefCell::default(),
            accepted: Notify::new(),
        }
    }

    fn has_notes(&self) -> bool {
        self.submissions.borrow().accepted.is_some()
    }

    /// Serves `claude` until the caller drops this. Returns only for an error
    /// that ends the run.
    async fn serve(&self, listener: &TcpListener, token: &str) -> Error {
        loop {
            let result = match listener.accept().await {
                Ok((stream, _)) => self.serve_connection(stream, token).await,
                Err(err) => return err.into(),
            };
            match result {
                Ok(()) => {}
                // The relay went away; `claude` may start it again.
                Err(Error::Io(err)) => debug!("MCP connection: {err}"),
                Err(err) => return err,
            }
        }
    }

    async fn serve_connection(&self, stream: TcpStream, token: &str) -> Result<()> {
        let (reader, mut writer) = stream.into_split();
        let mut reader = BufReader::new(reader);
        // Other users of the computer can connect too, but don't know the token.
        let mut sent = vec![0u8; token.len() + 1];
        let read = tokio::time::timeout(Duration::from_secs(5), reader.read_exact(&mut sent));
        let known = matches!(read.await, Ok(Ok(_)));
        if !known || sent != format!("{token}\n").as_bytes() {
            debug!("rejected an MCP connection without the right token");
            return Ok(());
        }
        let mut lines = reader.lines();
        while let Some(line) = lines.next_line().await? {
            let Ok(message) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if let Some(reply) = self.reply(&message).await? {
                writer.write_all(format!("{reply}\n").as_bytes()).await?;
            }
        }
        Ok(())
    }

    async fn reply(&self, message: &Value) -> Result<Option<Value>> {
        let Some(id) = message.get("id") else {
            return Ok(None); // a notification
        };
        let params = &message["params"];
        let result = match message["method"].as_str().unwrap_or_default() {
            "initialize" => json!({
                "protocolVersion": params["protocolVersion"],
                "capabilities": { "tools": {} },
                "serverInfo": { "name": SERVER, "version": env!("CARGO_PKG_VERSION") },
            }),
            "ping" => json!({}),
            "tools/list" => json!({ "tools": self.definitions() }),
            "tools/call" => {
                let name = params["name"].as_str().unwrap_or_default();
                let (text, is_error) = self.call(name, &params["arguments"]).await?;
                json!({ "content": [{ "type": "text", "text": text }], "isError": is_error })
            }
            method => {
                return Ok(Some(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": { "code": -32601, "message": format!("unknown method: {method}") },
                })));
            }
        };
        Ok(Some(
            json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        ))
    }

    fn definitions(&self) -> Vec<Value> {
        self.ctx
            .tool_defs
            .iter()
            .map(|tool| {
                json!({
                    "name": tool.name,
                    "description": tool.description,
                    "inputSchema": tool.input_schema,
                    // Otherwise `claude` saves long results to a file, which
                    // it has no tool to read.
                    "_meta": { "anthropic/maxResultSizeChars": 500_000 },
                })
            })
            .collect()
    }

    /// Returns the result text and whether it is an error.
    async fn call(&self, name: &str, input: &Value) -> Result<(String, bool)> {
        info!("calling tool: {}", agent::tool_detail(name, input));
        if name == "submit_release_notes" {
            return self.submit(input).await;
        }
        self.ctx.job.prop("message", &format!("Running {name}..."));
        let cached = self.cache.borrow().get(name, input).map(str::to_owned);
        let result = match cached {
            Some(content) => (content, false),
            None => match tools::dispatch(name, input, self.ctx.repo_root, self.ctx.forge).await {
                Ok(content) => {
                    self.cache.borrow_mut().insert(name, input, content.clone());
                    (content, false)
                }
                Err(err) => (format!("Error: {err}"), true),
            },
        };
        self.ctx.job.prop("message", "Thinking...");
        Ok(result)
    }

    async fn submit(&self, input: &Value) -> Result<(String, bool)> {
        let ctx = &self.ctx;
        let (notes, changelog) = (ctx.require_release_notes, ctx.require_changelog);
        // The token counts are only known at the end.
        let usage = Usage::default();
        let parsed = match agent::parse_submission(input, &usage, notes, changelog) {
            Ok(parsed) => parsed,
            Err(Error::Parse(message)) => {
                let mut submissions = self.submissions.borrow_mut();
                submissions.malformed.push(message.clone());
                if submissions.malformed.len() < MAX_MALFORMED_SUBMISSIONS {
                    submissions.rejected = true;
                    let retry = agent::submission_retry_message(
                        &message,
                        &StopReason::ToolUse,
                        notes,
                        changelog,
                    );
                    return Ok((retry, true));
                }
                agent::salvage_submission(input, &usage, notes, changelog, &submissions.malformed)?
            }
            Err(err) => return Err(err),
        };
        if ctx.verify_links {
            ctx.job.prop("message", "Verifying links...");
            if let Some(message) = agent::broken_links_message(&parsed, ctx.known_links).await {
                self.submissions.borrow_mut().rejected = true;
                return Ok((message, true));
            }
        }
        self.submissions.borrow_mut().accepted = Some(parsed);
        self.accepted.notify_one();
        Ok((ACCEPTED.into(), false))
    }
}

const ACCEPTED: &str = "Accepted. The task is complete: reply only with \"Done\".";

/// `communique mcp-relay`: connects the standard input and output that
/// `claude` talks to with the process that started `claude`.
pub fn relay() -> jdx_err::Result<()> {
    let variable = |name| {
        std::env::var(name)
            .map_err(|_| jdx_err::err!("mcp-relay is only for the `claude` that communique starts"))
    };
    let address = variable(RELAY_ADDRESS)?;
    let token = variable(RELAY_TOKEN)?;
    let mut incoming = std::net::TcpStream::connect(address).map_err(Error::from)?;
    let mut outgoing = incoming.try_clone().map_err(Error::from)?;
    writeln!(outgoing, "{token}").map_err(Error::from)?;
    std::thread::spawn(move || {
        let _ = pass_on(std::io::stdin().lock(), &mut outgoing);
        let _ = outgoing.shutdown(std::net::Shutdown::Both);
    });
    pass_on(&mut incoming, std::io::stdout().lock()).map_err(Error::from)?;
    Ok(())
}

/// Like `std::io::copy`, which may hold data back until more arrives. Here the
/// other side waits for each message before it sends the next one.
fn pass_on(mut from: impl Read, mut to: impl Write) -> std::io::Result<()> {
    let mut buffer = vec![0; 64 * 1024];
    loop {
        match from.read(&mut buffer) {
            Ok(0) => return Ok(()),
            Ok(n) => {
                to.write_all(&buffer[..n])?;
                to.flush()?;
            }
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
            Err(err) => return Err(err),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    #[tokio::test]
    async fn accepted_notes_end_a_long_wait() {
        let (stdout, _open) = tokio::io::duplex(64);
        let (accepted, has_notes) = (Notify::new(), Cell::new(false));
        let limits = SilenceLimits {
            before: Duration::from_secs(3600),
            after: Duration::from_millis(20),
        };
        let read = read_events(BufReader::new(stdout), false, limits, &accepted, || {
            has_notes.get()
        });
        let accept = async {
            tokio::time::sleep(Duration::from_millis(20)).await;
            has_notes.set(true);
            accepted.notify_one();
        };
        let both = async { tokio::join!(read, accept).0 };
        let report = tokio::time::timeout(Duration::from_secs(10), both).await;
        assert!(!report.expect("still waiting").unwrap().finished);
    }
}
