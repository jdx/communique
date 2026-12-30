use std::path::Path;
use std::sync::Arc;

use clx::progress::ProgressJob;
use log::info;

use crate::error::{Error, Result};
use crate::forge::ForgeClient;
use crate::links;
use crate::llm::{LlmClient, StopReason, ToolDefinition, ToolResult, Usage};
use crate::output::{self, ParsedOutput};
use crate::tools;

pub(crate) const MAX_ITERATIONS: usize = 25;
pub(crate) const MAX_MALFORMED_SUBMISSIONS: usize = 3;

pub(crate) fn parse_submission(
    input: &serde_json::Value,
    usage: &Usage,
    require_release_notes: bool,
    require_changelog: bool,
) -> Result<ParsedOutput> {
    let changelog = require_changelog.then(|| field_as_string(input, "changelog"));
    let release_title = require_release_notes.then(|| field_as_string(input, "release_title"));
    let release_body = require_release_notes.then(|| field_as_string(input, "release_body"));

    let mut problems = Vec::new();
    for res in changelog
        .iter()
        .chain(release_title.iter())
        .chain(release_body.iter())
    {
        if let Err(Error::Parse(msg)) = res {
            problems.push(msg.clone());
        }
    }
    if !problems.is_empty() {
        return Err(Error::Parse(problems.join("; ")));
    }

    Ok(ParsedOutput {
        changelog: changelog.transpose()?.unwrap_or_default(),
        release_title: release_title.transpose()?.unwrap_or_default(),
        release_body: release_body.transpose()?.unwrap_or_default(),
        review: crate::workflow::Review::from_submission(input),
        usage: usage.clone(),
    })
}

fn field_as_string(input: &serde_json::Value, field: &str) -> Result<String> {
    let value = &input[field];
    if value.is_null() {
        return Err(Error::Parse(format!("missing `{field}`")));
    }
    match value.as_str() {
        Some(s) if !s.trim().is_empty() => Ok(s.to_string()),
        Some(_) => Err(Error::Parse(format!("`{field}` cannot be empty"))),
        None => Err(Error::Parse(format!(
            "`{field}` must be a string (got {})",
            json_type_name(value)
        ))),
    }
}

fn json_type_name(value: &serde_json::Value) -> &'static str {
    match value {
        serde_json::Value::Null => "null",
        serde_json::Value::Bool(_) => "boolean",
        serde_json::Value::Number(_) => "number",
        serde_json::Value::String(_) => "string",
        serde_json::Value::Array(_) => "array",
        serde_json::Value::Object(_) => "object",
    }
}

/// Best-effort parse for models that return the requested fields using the
/// wrong JSON types. Missing content is never invented: in particular, a
/// changelog must not silently become the editorial release body.
fn parse_submission_lenient(
    input: &serde_json::Value,
    usage: &Usage,
    require_release_notes: bool,
    require_changelog: bool,
) -> Option<ParsedOutput> {
    let (release_title, release_body) = if require_release_notes {
        (
            non_empty_coerced(&input["release_title"])?,
            non_empty_coerced(&input["release_body"])?,
        )
    } else {
        (String::new(), String::new())
    };
    let changelog = if require_changelog {
        non_empty_coerced(&input["changelog"])?
    } else {
        String::new()
    };

    Some(ParsedOutput {
        changelog,
        release_title,
        release_body,
        review: crate::workflow::Review::from_submission(input),
        usage: usage.clone(),
    })
}

fn non_empty_coerced(value: &serde_json::Value) -> Option<String> {
    coerce_to_string(value).filter(|s| !s.trim().is_empty())
}

fn coerce_to_string(value: &serde_json::Value) -> Option<String> {
    match value {
        serde_json::Value::Null => None,
        serde_json::Value::String(s) => Some(s.clone()),
        serde_json::Value::Bool(b) => Some(b.to_string()),
        serde_json::Value::Number(n) => Some(n.to_string()),
        serde_json::Value::Array(arr) => {
            let parts: Vec<String> = arr.iter().filter_map(coerce_to_string).collect();
            (!parts.is_empty()).then(|| parts.join("\n"))
        }
        serde_json::Value::Object(_) => serde_json::to_string_pretty(value).ok(),
    }
}

/// Accepts the last of too many malformed submissions when its content can be
/// recovered, and otherwise reports what was wrong with them.
pub(crate) fn salvage_submission(
    input: &serde_json::Value,
    usage: &Usage,
    require_release_notes: bool,
    require_changelog: bool,
    reasons: &[String],
) -> Result<ParsedOutput> {
    let attempts = reasons.len();
    let received = serde_json::to_string_pretty(input).unwrap_or_default();
    if let Some(parsed) =
        parse_submission_lenient(input, usage, require_release_notes, require_changelog)
    {
        log::warn!(
            "submit_release_notes was malformed {attempts} times ({}); salvaging the last attempt. Received input:\n{received}",
            reasons.join("; ")
        );
        return Ok(parsed);
    }
    let span = (0, received.len()).into();
    Err(Error::MalformedSubmission {
        attempts,
        reasons: reasons.join("\n  - "),
        src: jdx_err::Source::new("last submit_release_notes input", received),
        span,
    })
}

/// Asks the model to correct links that don't work. `None` when all of them do.
pub(crate) async fn broken_links_message(
    parsed: &ParsedOutput,
    known_links: &[String],
) -> Option<String> {
    let broken = links::verify(&[&parsed.changelog, &parsed.release_body], known_links).await;
    if broken.is_empty() {
        return None;
    }
    let summary = broken
        .iter()
        .map(|(url, reason)| format!("  {url} ({reason})"))
        .collect::<Vec<_>>()
        .join("\n");
    info!("broken links found, asking model to fix: {summary}");
    Some(format!(
        "The following links are broken:\n{summary}\n\n\
         Please fix or remove these URLs and call submit_release_notes again."
    ))
}

pub struct AgentContext<'a> {
    pub client: &'a dyn LlmClient,
    pub system: &'a str,
    pub user_message: &'a str,
    pub tool_defs: Vec<ToolDefinition>,
    pub repo_root: &'a Path,
    pub forge: Option<&'a ForgeClient>,
    pub verify_links: bool,
    /// URLs the link check accepts without requesting them.
    pub known_links: &'a [String],
    pub require_release_notes: bool,
    pub require_changelog: bool,
    pub job: &'a Arc<ProgressJob>,
}

pub async fn run(ctx: AgentContext<'_>) -> Result<ParsedOutput> {
    let AgentContext {
        client,
        system,
        user_message,
        tool_defs,
        repo_root,
        forge,
        verify_links,
        known_links,
        require_release_notes,
        require_changelog,
        job,
    } = ctx;

    let mut conversation = client.new_conversation(user_message);
    let mut cache = tools::ToolCache::new();
    let mut total_usage = Usage::default();
    let mut malformed_reasons: Vec<String> = Vec::new();
    let mut last_malformed_input: Option<serde_json::Value> = None;

    for iteration in 0..MAX_ITERATIONS {
        info!("agent iteration {}", iteration + 1);
        job.prop(
            "message",
            &format!("Thinking... (iteration {})", iteration + 1),
        );

        let response = client
            .send_turn(system, &mut conversation, &tool_defs)
            .await?;

        info!(
            "usage: {} input ({} cache read, {} cache write), {} output tokens",
            response.usage.input_tokens,
            response.usage.cache_read_input_tokens,
            response.usage.cache_creation_input_tokens,
            response.usage.output_tokens
        );
        total_usage += response.usage.clone();

        // Check for submit_release_notes tool call — this is the final output
        let mut submit = None;
        let mut malformed_submit = Vec::new();
        for tc in &response.tool_calls {
            if tc.name == "submit_release_notes" {
                match parse_submission(
                    &tc.input,
                    &total_usage,
                    require_release_notes,
                    require_changelog,
                ) {
                    Ok(parsed) => submit = Some((tc.id.clone(), parsed)),
                    Err(Error::Parse(message)) => {
                        malformed_reasons.push(message.clone());
                        last_malformed_input = Some(tc.input.clone());
                        malformed_submit.push(ToolResult {
                            tool_call_id: tc.id.clone(),
                            content: submission_retry_message(
                                &message,
                                &response.stop_reason,
                                require_release_notes,
                                require_changelog,
                            ),
                            is_error: true,
                        });
                    }
                    Err(err) => return Err(err),
                }
            }
        }

        if let Some((tool_call_id, parsed)) = submit {
            if verify_links {
                job.prop("message", "Verifying links...");
                if let Some(content) = broken_links_message(&parsed, known_links).await {
                    let mut results = vec![ToolResult {
                        tool_call_id: tool_call_id.clone(),
                        content,
                        is_error: true,
                    }];
                    results.extend(skipped_call_results(&response.tool_calls, &results));
                    client.append_tool_results(&mut conversation, &results);
                    continue;
                }
            }
            return Ok(parsed);
        }

        if !malformed_submit.is_empty() {
            if malformed_reasons.len() >= MAX_MALFORMED_SUBMISSIONS
                && let Some(input) = &last_malformed_input
            {
                return salvage_submission(
                    input,
                    &total_usage,
                    require_release_notes,
                    require_changelog,
                    &malformed_reasons,
                );
            }
            let skipped = skipped_call_results(&response.tool_calls, &malformed_submit);
            malformed_submit.extend(skipped);
            client.append_tool_results(&mut conversation, &malformed_submit);
            continue;
        }

        if response.stop_reason == StopReason::MaxTokens {
            return Err(Error::Llm(
                "model response reached max_tokens before completing release notes; increase --max-tokens or defaults.max_tokens".into(),
            ));
        }

        if response.tool_calls.is_empty() || response.stop_reason == StopReason::EndTurn {
            // Fallback: try to parse text content as release notes
            if let Some(text) = &response.text
                && let Some(parsed) = output::parse_text_fallback(text)
            {
                log::warn!("model did not call submit_release_notes; falling back to text parsing");
                return Ok(parsed);
            }
            return Err(Error::Llm(
                "model finished without calling submit_release_notes".into(),
            ));
        }

        // Execute tools: use cache for repeated calls, dispatch uncached concurrently
        let details: Vec<_> = response
            .tool_calls
            .iter()
            .map(|tc| tool_detail(&tc.name, &tc.input))
            .collect();
        for detail in &details {
            info!("calling tool: {detail}");
        }

        // Snapshot cache hits before dispatching
        let cache_hits: Vec<Option<String>> = response
            .tool_calls
            .iter()
            .map(|tc| cache.get(&tc.name, &tc.input).map(|s| s.to_string()))
            .collect();
        let hit_count = cache_hits.iter().filter(|c| c.is_some()).count();
        let dispatch_count = response.tool_calls.len() - hit_count;

        if hit_count > 0 {
            info!("{hit_count} tool call(s) served from cache");
        }
        if dispatch_count > 0 {
            job.prop(
                "message",
                &format!(
                    "Running {} tool{}...{}",
                    dispatch_count,
                    if dispatch_count == 1 { "" } else { "s" },
                    if hit_count > 0 {
                        format!(" ({hit_count} cached)")
                    } else {
                        String::new()
                    }
                ),
            );
        }

        // Dispatch only uncached tool calls concurrently
        let dispatch_indices: Vec<usize> = cache_hits
            .iter()
            .enumerate()
            .filter(|(_, c)| c.is_none())
            .map(|(i, _)| i)
            .collect();
        let futures: Vec<_> = dispatch_indices
            .iter()
            .map(|&i| {
                let tc = &response.tool_calls[i];
                tools::dispatch(&tc.name, &tc.input, repo_root, forge)
            })
            .collect();
        let dispatch_outcomes = futures_util::future::join_all(futures).await;

        // Merge cached + dispatched results in original order
        let mut dispatch_iter = dispatch_outcomes.into_iter();
        let results: Vec<_> = response
            .tool_calls
            .iter()
            .zip(cache_hits)
            .map(|(tc, cached)| {
                if let Some(content) = cached {
                    ToolResult {
                        tool_call_id: tc.id.clone(),
                        content,
                        is_error: false,
                    }
                } else {
                    match dispatch_iter.next().unwrap() {
                        Ok(output) => {
                            info!("tool {}: {} bytes", tc.name, output.len());
                            cache.insert(&tc.name, &tc.input, output.clone());
                            ToolResult {
                                tool_call_id: tc.id.clone(),
                                content: output,
                                is_error: false,
                            }
                        }
                        Err(e) => {
                            info!("tool {} error: {e}", tc.name);
                            ToolResult {
                                tool_call_id: tc.id.clone(),
                                content: format!("Error: {e}"),
                                is_error: true,
                            }
                        }
                    }
                }
            })
            .collect();

        client.append_tool_results(&mut conversation, &results);
    }

    Err(Error::Llm(format!(
        "agent loop exceeded {MAX_ITERATIONS} iterations"
    )))
}

/// Every tool call needs a result in the replayed history, so calls that
/// shared a response with a rejected submission get an explicit error result.
fn skipped_call_results(
    calls: &[crate::llm::ToolCall],
    answered: &[ToolResult],
) -> Vec<ToolResult> {
    calls
        .iter()
        .filter(|tc| !answered.iter().any(|r| r.tool_call_id == tc.id))
        .map(|tc| ToolResult {
            tool_call_id: tc.id.clone(),
            content: "Not run: the submit_release_notes call in the same response was rejected. Call this tool again if you still need it.".into(),
            is_error: true,
        })
        .collect()
}

pub(crate) fn submission_retry_message(
    message: &str,
    stop_reason: &StopReason,
    require_release_notes: bool,
    require_changelog: bool,
) -> String {
    let fields = match (require_release_notes, require_changelog) {
        (true, true) => "release_title, release_body, and changelog",
        (true, false) => "release_title and release_body",
        (false, true) => "changelog",
        (false, false) => unreachable!("at least one output must be required"),
    };
    if *stop_reason == StopReason::MaxTokens {
        let budget_hint = match (require_release_notes, require_changelog) {
            (true, true) => {
                "prioritize a complete editorial release_body, group related changes, omit minor or internal details, and do not repeat an oversized changelog"
            }
            (true, false) => {
                "prioritize a complete editorial release_body, group related changes, and omit minor or internal details"
            }
            (false, true) => {
                "produce a concise grouped changelog and omit minor or internal details"
            }
            (false, false) => unreachable!("at least one output must be required"),
        };
        format!(
            "Error: the response reached max_tokens before the submission was complete ({message}).\n\nCall submit_release_notes again with non-empty string values for {fields}. Keep the response within the available budget: {budget_hint}."
        )
    } else {
        format!(
            "Error: {message}\n\nPlease call submit_release_notes again with non-empty string values for {fields}."
        )
    }
}

pub(crate) fn tool_detail(name: &str, input: &serde_json::Value) -> String {
    match name {
        "read_file" => {
            let path = input["path"].as_str().unwrap_or("?");
            format!("read_file({path})")
        }
        "list_files" => match input["glob"].as_str() {
            Some(glob) => format!("list_files({glob})"),
            None => "list_files".into(),
        },
        "grep" => {
            let pattern = input["pattern"].as_str().unwrap_or("?");
            format!("grep({pattern})")
        }
        "get_pr" => {
            let number = &input["number"];
            format!("get_pr(#{number})")
        }
        "get_pr_diff" => {
            let number = &input["number"];
            format!("get_pr_diff(#{number})")
        }
        _ => name.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use clx::progress::ProgressJobBuilder;
    use serde_json::json;

    use super::*;
    use crate::llm::{StopReason, ToolCall, TurnResponse};
    use crate::test_helpers::{MockLlmClient, fake_usage, submit_tool_call};

    #[test]
    fn test_field_as_string_rejects_empty() {
        let input = json!({ "changelog": "" });
        let err = field_as_string(&input, "changelog").unwrap_err();
        assert!(err.to_string().contains("cannot be empty"), "err: {err}");

        let input = json!({ "changelog": "   \n\t  " });
        let err = field_as_string(&input, "changelog").unwrap_err();
        assert!(err.to_string().contains("cannot be empty"), "err: {err}");
    }

    #[test]
    fn test_detailed_only_submission_does_not_require_changelog() {
        let input = json!({
            "release_title": "A useful title",
            "release_body": "A useful editorial body",
        });
        let result = parse_submission(&input, &fake_usage(), true, false).unwrap();
        assert!(result.changelog.is_empty());
        assert_eq!(result.release_title, "A useful title");
        assert_eq!(result.release_body, "A useful editorial body");
    }

    #[test]
    fn test_changelog_only_submission_does_not_require_release_notes() {
        let input = json!({ "changelog": "## Fixed\n- A useful fix" });
        let result = parse_submission(&input, &fake_usage(), false, true).unwrap();
        assert_eq!(result.changelog, "## Fixed\n- A useful fix");
        assert!(result.release_title.is_empty());
        assert!(result.release_body.is_empty());
    }

    #[test]
    fn test_max_tokens_retry_prioritizes_editorial_body() {
        let message =
            submission_retry_message("missing `release_body`", &StopReason::MaxTokens, true, true);
        assert!(message.contains("reached max_tokens"));
        assert!(message.contains("prioritize a complete editorial release_body"));
        assert!(message.contains("do not repeat an oversized changelog"));
    }

    #[test]
    fn test_max_tokens_retry_matches_requested_artifacts() {
        let release_only = submission_retry_message(
            "missing `release_body`",
            &StopReason::MaxTokens,
            true,
            false,
        );
        assert!(release_only.contains("release_title and release_body"));
        assert!(!release_only.contains("changelog"));

        let changelog_only =
            submission_retry_message("missing `changelog`", &StopReason::MaxTokens, false, true);
        assert!(changelog_only.contains("concise grouped changelog"));
        assert!(!changelog_only.contains("release_body"));
    }

    #[test]
    fn test_lenient_missing_release_body_is_not_salvaged() {
        let input = json!({
            "release_body": [""],
            "changelog": "- Fixed X",
            "release_title": "Fix X",
        });
        assert!(parse_submission_lenient(&input, &fake_usage(), true, true).is_none());
    }

    #[tokio::test]
    async fn test_direct_submission() {
        let client = MockLlmClient::new(vec![TurnResponse {
            tool_calls: vec![submit_tool_call("log", "v1.0", "body")],
            text: None,
            stop_reason: StopReason::ToolUse,
            usage: fake_usage(),
        }]);
        let job = Arc::new(ProgressJobBuilder::new().build());
        let tmp = std::env::temp_dir();
        let ctx = AgentContext {
            client: &client,
            system: "",
            user_message: "",
            tool_defs: vec![],
            repo_root: &tmp,
            forge: None,
            verify_links: false,
            known_links: &[],
            require_release_notes: true,
            require_changelog: true,
            job: &job,
        };
        let result = run(ctx).await.unwrap();
        assert_eq!(result.changelog, "log");
        assert_eq!(result.release_title, "v1.0");
        assert_eq!(result.release_body, "body");
    }

    #[tokio::test]
    async fn test_changelog_only_direct_submission() {
        let client = MockLlmClient::new(vec![TurnResponse {
            tool_calls: vec![ToolCall {
                id: "call_1".into(),
                name: "submit_release_notes".into(),
                input: json!({ "changelog": "## Fixed\n- A useful fix" }),
            }],
            text: None,
            stop_reason: StopReason::ToolUse,
            usage: fake_usage(),
        }]);
        let job = Arc::new(ProgressJobBuilder::new().build());
        let tmp = std::env::temp_dir();
        let ctx = AgentContext {
            client: &client,
            system: "",
            user_message: "",
            tool_defs: vec![],
            repo_root: &tmp,
            forge: None,
            verify_links: false,
            known_links: &[],
            require_release_notes: false,
            require_changelog: true,
            job: &job,
        };
        let result = run(ctx).await.unwrap();
        assert_eq!(result.changelog, "## Fixed\n- A useful fix");
        assert!(result.release_title.is_empty());
        assert!(result.release_body.is_empty());
    }

    #[tokio::test]
    async fn test_tool_use_then_submission() {
        let client = MockLlmClient::new(vec![
            TurnResponse {
                tool_calls: vec![ToolCall {
                    id: "call_0".into(),
                    name: "read_file".into(),
                    input: json!({"path": "README.md"}),
                }],
                text: None,
                stop_reason: StopReason::ToolUse,
                usage: fake_usage(),
            },
            TurnResponse {
                tool_calls: vec![submit_tool_call("changes", "v2.0", "notes")],
                text: None,
                stop_reason: StopReason::ToolUse,
                usage: fake_usage(),
            },
        ]);
        let job = Arc::new(ProgressJobBuilder::new().build());
        let tmp = std::env::temp_dir();
        let ctx = AgentContext {
            client: &client,
            system: "",
            user_message: "",
            tool_defs: vec![],
            repo_root: &tmp,
            forge: None,
            verify_links: false,
            known_links: &[],
            require_release_notes: true,
            require_changelog: true,
            job: &job,
        };
        let result = run(ctx).await.unwrap();
        assert_eq!(result.changelog, "changes");
        assert_eq!(result.release_title, "v2.0");
        assert_eq!(result.release_body, "notes");
    }

    #[tokio::test]
    async fn test_end_turn_without_submission() {
        let client = MockLlmClient::new(vec![TurnResponse {
            tool_calls: vec![],
            text: None,
            stop_reason: StopReason::EndTurn,
            usage: fake_usage(),
        }]);
        let job = Arc::new(ProgressJobBuilder::new().build());
        let tmp = std::env::temp_dir();
        let ctx = AgentContext {
            client: &client,
            system: "",
            user_message: "",
            tool_defs: vec![],
            repo_root: &tmp,
            forge: None,
            verify_links: false,
            known_links: &[],
            require_release_notes: true,
            require_changelog: true,
            job: &job,
        };
        let err = run(ctx).await.unwrap_err();
        assert!(matches!(err, Error::Llm(_)));
        assert!(err.to_string().contains("without calling"));
    }

    #[tokio::test]
    async fn test_end_turn_text_fallback() {
        let client = MockLlmClient::new(vec![TurnResponse {
            tool_calls: vec![],
            text: Some("# Cool Release\n\nSome great changes\n- Added X".into()),
            stop_reason: StopReason::EndTurn,
            usage: fake_usage(),
        }]);
        let job = Arc::new(ProgressJobBuilder::new().build());
        let tmp = std::env::temp_dir();
        let ctx = AgentContext {
            client: &client,
            system: "",
            user_message: "",
            tool_defs: vec![],
            repo_root: &tmp,
            forge: None,
            verify_links: false,
            known_links: &[],
            require_release_notes: true,
            require_changelog: true,
            job: &job,
        };
        let result = run(ctx).await.unwrap();
        assert_eq!(result.release_title, "Cool Release");
        assert_eq!(result.release_body, "Some great changes\n- Added X");
    }

    #[tokio::test]
    async fn test_empty_tool_calls() {
        let client = MockLlmClient::new(vec![TurnResponse {
            tool_calls: vec![],
            text: None,
            stop_reason: StopReason::ToolUse,
            usage: fake_usage(),
        }]);
        let job = Arc::new(ProgressJobBuilder::new().build());
        let tmp = std::env::temp_dir();
        let ctx = AgentContext {
            client: &client,
            system: "",
            user_message: "",
            tool_defs: vec![],
            repo_root: &tmp,
            forge: None,
            verify_links: false,
            known_links: &[],
            require_release_notes: true,
            require_changelog: true,
            job: &job,
        };
        let err = run(ctx).await.unwrap_err();
        assert!(matches!(err, Error::Llm(_)));
    }

    #[tokio::test]
    async fn test_max_tokens_text_is_not_published_as_release_notes() {
        let client = MockLlmClient::new(vec![TurnResponse {
            tool_calls: vec![],
            text: Some("# Partial title\n\nTruncated body".into()),
            stop_reason: StopReason::MaxTokens,
            usage: fake_usage(),
        }]);
        let job = Arc::new(ProgressJobBuilder::new().build());
        let tmp = std::env::temp_dir();
        let ctx = AgentContext {
            client: &client,
            system: "",
            user_message: "",
            tool_defs: vec![],
            repo_root: &tmp,
            forge: None,
            verify_links: false,
            known_links: &[],
            require_release_notes: true,
            require_changelog: false,
            job: &job,
        };
        let err = run(ctx).await.unwrap_err();
        assert!(matches!(err, Error::Llm(_)));
        assert!(err.to_string().contains("reached max_tokens"));
    }

    #[tokio::test]
    async fn test_missing_changelog_field_retries_submission() {
        let client = MockLlmClient::new(vec![
            TurnResponse {
                tool_calls: vec![ToolCall {
                    id: "call_1".into(),
                    name: "submit_release_notes".into(),
                    input: json!({
                        "release_title": "v1.0",
                        "release_body": "body",
                    }),
                }],
                text: None,
                stop_reason: StopReason::ToolUse,
                usage: fake_usage(),
            },
            TurnResponse {
                tool_calls: vec![submit_tool_call("log", "v1.0", "body")],
                text: None,
                stop_reason: StopReason::ToolUse,
                usage: fake_usage(),
            },
        ]);
        let job = Arc::new(ProgressJobBuilder::new().build());
        let tmp = std::env::temp_dir();
        let ctx = AgentContext {
            client: &client,
            system: "",
            user_message: "",
            tool_defs: vec![],
            repo_root: &tmp,
            forge: None,
            verify_links: false,
            known_links: &[],
            require_release_notes: true,
            require_changelog: true,
            job: &job,
        };
        let result = run(ctx).await.unwrap();
        assert_eq!(result.changelog, "log");
        assert_eq!(result.release_title, "v1.0");
        assert_eq!(result.release_body, "body");
    }

    #[tokio::test]
    async fn test_missing_release_title_field_retries_submission() {
        let client = MockLlmClient::new(vec![
            TurnResponse {
                tool_calls: vec![ToolCall {
                    id: "call_1".into(),
                    name: "submit_release_notes".into(),
                    input: json!({
                        "changelog": "log",
                        "release_body": "body",
                    }),
                }],
                text: None,
                stop_reason: StopReason::ToolUse,
                usage: fake_usage(),
            },
            TurnResponse {
                tool_calls: vec![submit_tool_call("log", "v1.0", "body")],
                text: None,
                stop_reason: StopReason::ToolUse,
                usage: fake_usage(),
            },
        ]);
        let job = Arc::new(ProgressJobBuilder::new().build());
        let tmp = std::env::temp_dir();
        let ctx = AgentContext {
            client: &client,
            system: "",
            user_message: "",
            tool_defs: vec![],
            repo_root: &tmp,
            forge: None,
            verify_links: false,
            known_links: &[],
            require_release_notes: true,
            require_changelog: true,
            job: &job,
        };
        let result = run(ctx).await.unwrap();
        assert_eq!(result.changelog, "log");
        assert_eq!(result.release_title, "v1.0");
        assert_eq!(result.release_body, "body");
    }

    #[tokio::test]
    async fn test_missing_release_body_field_retries_submission() {
        let client = MockLlmClient::new(vec![
            TurnResponse {
                tool_calls: vec![ToolCall {
                    id: "call_1".into(),
                    name: "submit_release_notes".into(),
                    input: json!({
                        "changelog": "log",
                        "release_title": "v1.0",
                    }),
                }],
                text: None,
                stop_reason: StopReason::ToolUse,
                usage: fake_usage(),
            },
            TurnResponse {
                tool_calls: vec![submit_tool_call("log", "v1.0", "body")],
                text: None,
                stop_reason: StopReason::ToolUse,
                usage: fake_usage(),
            },
        ]);
        let job = Arc::new(ProgressJobBuilder::new().build());
        let tmp = std::env::temp_dir();
        let ctx = AgentContext {
            client: &client,
            system: "",
            user_message: "",
            tool_defs: vec![],
            repo_root: &tmp,
            forge: None,
            verify_links: false,
            known_links: &[],
            require_release_notes: true,
            require_changelog: true,
            job: &job,
        };
        let result = run(ctx).await.unwrap();
        assert_eq!(result.changelog, "log");
        assert_eq!(result.release_title, "v1.0");
        assert_eq!(result.release_body, "body");
    }

    #[tokio::test]
    async fn test_malformed_submission_does_not_replace_body_with_changelog() {
        // A changelog is not a safe substitute for editorial release notes.
        let partial = |id: &str| ToolCall {
            id: id.into(),
            name: "submit_release_notes".into(),
            input: json!({
                "changelog": "- Added X\n- Fixed Y",
                "release_title": "v1.0",
            }),
        };
        let client = MockLlmClient::new(vec![
            TurnResponse {
                tool_calls: vec![partial("call_1")],
                text: None,
                stop_reason: StopReason::ToolUse,
                usage: fake_usage(),
            },
            TurnResponse {
                tool_calls: vec![partial("call_2")],
                text: None,
                stop_reason: StopReason::ToolUse,
                usage: fake_usage(),
            },
            TurnResponse {
                tool_calls: vec![partial("call_3")],
                text: None,
                stop_reason: StopReason::MaxTokens,
                usage: fake_usage(),
            },
        ]);
        let job = Arc::new(ProgressJobBuilder::new().build());
        let tmp = std::env::temp_dir();
        let ctx = AgentContext {
            client: &client,
            system: "",
            user_message: "",
            tool_defs: vec![],
            repo_root: &tmp,
            forge: None,
            verify_links: false,
            known_links: &[],
            require_release_notes: true,
            require_changelog: true,
            job: &job,
        };
        let err = run(ctx).await.unwrap_err();
        assert!(matches!(err, Error::MalformedSubmission { .. }));
    }

    #[tokio::test]
    async fn test_malformed_submission_retry_limit_unsalvageable() {
        // All three content fields missing — nothing to salvage, so we error
        // out with a descriptive message listing the parse failures.
        let empty = |id: &str| ToolCall {
            id: id.into(),
            name: "submit_release_notes".into(),
            input: json!({}),
        };
        let client = MockLlmClient::new(vec![
            TurnResponse {
                tool_calls: vec![empty("call_1")],
                text: None,
                stop_reason: StopReason::ToolUse,
                usage: fake_usage(),
            },
            TurnResponse {
                tool_calls: vec![empty("call_2")],
                text: None,
                stop_reason: StopReason::ToolUse,
                usage: fake_usage(),
            },
            TurnResponse {
                tool_calls: vec![empty("call_3")],
                text: None,
                stop_reason: StopReason::ToolUse,
                usage: fake_usage(),
            },
        ]);
        let job = Arc::new(ProgressJobBuilder::new().build());
        let tmp = std::env::temp_dir();
        let ctx = AgentContext {
            client: &client,
            system: "",
            user_message: "",
            tool_defs: vec![],
            repo_root: &tmp,
            forge: None,
            verify_links: false,
            known_links: &[],
            require_release_notes: true,
            require_changelog: true,
            job: &job,
        };
        let err = run(ctx).await.unwrap_err();
        assert!(
            matches!(err, Error::MalformedSubmission { .. }),
            "err: {err:?}"
        );
        let msg = err.to_string();
        assert!(msg.contains("malformed 3 times"), "message: {msg}");
        // The specific reasons live in the diagnostic help text, not the short
        // Display string. All three missing fields should be listed — verifies
        // that parse_submission collects every field's error rather than
        // short-circuiting on the first.
        if let Error::MalformedSubmission { reasons, span, .. } = &err {
            assert!(reasons.contains("changelog"), "reasons: {reasons}");
            assert!(reasons.contains("release_title"), "reasons: {reasons}");
            assert!(reasons.contains("release_body"), "reasons: {reasons}");
            assert!(!span.is_empty(), "span should point into source");
        }
    }

    #[test]
    fn test_parse_submission_collects_all_field_errors() {
        // Regression: parse_submission used to short-circuit on the first `?`
        // error. With {} input, only `changelog` was reported, which made the
        // diagnostic list three identical lines instead of all three missing
        // fields.
        let err = parse_submission(&json!({}), &fake_usage(), true, true).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("changelog"), "msg: {msg}");
        assert!(msg.contains("release_title"), "msg: {msg}");
        assert!(msg.contains("release_body"), "msg: {msg}");
    }

    #[tokio::test]
    async fn test_lenient_coerces_non_string_fields() {
        // Model returns changelog as an array instead of a string. First two
        // attempts fail (retrying); on the third we salvage via coercion.
        let make = |id: &str| ToolCall {
            id: id.into(),
            name: "submit_release_notes".into(),
            input: json!({
                "changelog": ["- Added X", "- Fixed Y"],
                "release_title": "v2.0",
                "release_body": "Full body",
            }),
        };
        let client = MockLlmClient::new(vec![
            TurnResponse {
                tool_calls: vec![make("c1")],
                text: None,
                stop_reason: StopReason::ToolUse,
                usage: fake_usage(),
            },
            TurnResponse {
                tool_calls: vec![make("c2")],
                text: None,
                stop_reason: StopReason::ToolUse,
                usage: fake_usage(),
            },
            TurnResponse {
                tool_calls: vec![make("c3")],
                text: None,
                stop_reason: StopReason::MaxTokens,
                usage: fake_usage(),
            },
        ]);
        let job = Arc::new(ProgressJobBuilder::new().build());
        let tmp = std::env::temp_dir();
        let ctx = AgentContext {
            client: &client,
            system: "",
            user_message: "",
            tool_defs: vec![],
            repo_root: &tmp,
            forge: None,
            verify_links: false,
            known_links: &[],
            require_release_notes: true,
            require_changelog: true,
            job: &job,
        };
        let result = run(ctx).await.unwrap();
        assert_eq!(result.changelog, "- Added X\n- Fixed Y");
        assert_eq!(result.release_title, "v2.0");
        assert_eq!(result.release_body, "Full body");
    }

    #[tokio::test]
    async fn test_verify_links_pass_on_first_try() {
        let server = wiremock::MockServer::start().await;
        wiremock::Mock::given(wiremock::matchers::method("HEAD"))
            .respond_with(wiremock::ResponseTemplate::new(200))
            .mount(&server)
            .await;

        let url = format!("{}/valid", server.uri());
        let client = MockLlmClient::new(vec![TurnResponse {
            tool_calls: vec![ToolCall {
                id: "call_1".into(),
                name: "submit_release_notes".into(),
                input: json!({
                    "changelog": "changes",
                    "release_title": "v1.0",
                    "release_body": format!("See {url}"),
                }),
            }],
            text: None,
            stop_reason: StopReason::ToolUse,
            usage: fake_usage(),
        }]);
        let job = Arc::new(ProgressJobBuilder::new().build());
        let tmp = std::env::temp_dir();
        let ctx = AgentContext {
            client: &client,
            system: "",
            user_message: "",
            tool_defs: vec![],
            repo_root: &tmp,
            forge: None,
            verify_links: true,
            known_links: &[],
            require_release_notes: true,
            require_changelog: true,
            job: &job,
        };
        let result = run(ctx).await.unwrap();
        assert_eq!(result.changelog, "changes");
        assert_eq!(result.release_body, format!("See {url}"));
    }

    #[tokio::test]
    async fn test_verify_links_retry() {
        let server = wiremock::MockServer::start().await;
        wiremock::Mock::given(wiremock::matchers::method("HEAD"))
            .respond_with(wiremock::ResponseTemplate::new(404))
            .mount(&server)
            .await;

        let broken_url = format!("{}/broken", server.uri());
        let client = MockLlmClient::new(vec![
            // First: submit with broken link
            TurnResponse {
                tool_calls: vec![ToolCall {
                    id: "call_1".into(),
                    name: "submit_release_notes".into(),
                    input: json!({
                        "changelog": "changes",
                        "release_title": "v1.0",
                        "release_body": format!("See {broken_url}"),
                    }),
                }],
                text: None,
                stop_reason: StopReason::ToolUse,
                usage: fake_usage(),
            },
            // Second: submit without broken link
            TurnResponse {
                tool_calls: vec![submit_tool_call("changes", "v1.0", "Fixed notes")],
                text: None,
                stop_reason: StopReason::ToolUse,
                usage: fake_usage(),
            },
        ]);
        let job = Arc::new(ProgressJobBuilder::new().build());
        let tmp = std::env::temp_dir();
        let ctx = AgentContext {
            client: &client,
            system: "",
            user_message: "",
            tool_defs: vec![],
            repo_root: &tmp,
            forge: None,
            verify_links: true,
            known_links: &[],
            require_release_notes: true,
            require_changelog: true,
            job: &job,
        };
        let result = run(ctx).await.unwrap();
        assert_eq!(result.release_body, "Fixed notes");
    }

    #[tokio::test]
    async fn test_verify_links_accepts_known_links_without_a_request() {
        let server = wiremock::MockServer::start().await;
        wiremock::Mock::given(wiremock::matchers::any())
            .respond_with(wiremock::ResponseTemplate::new(404))
            .expect(0)
            .mount(&server)
            .await;

        let pr_url = format!("{}/o/r/pull/7", server.uri());
        let body = format!("Fixed in [#7]({pr_url})");
        let client = MockLlmClient::new(vec![TurnResponse {
            tool_calls: vec![submit_tool_call("changes", "v1.0", &body)],
            text: None,
            stop_reason: StopReason::ToolUse,
            usage: fake_usage(),
        }]);
        let job = Arc::new(ProgressJobBuilder::new().build());
        let tmp = std::env::temp_dir();
        let known_links = vec![pr_url];
        let ctx = AgentContext {
            client: &client,
            system: "",
            user_message: "",
            tool_defs: vec![],
            repo_root: &tmp,
            forge: None,
            verify_links: true,
            known_links: &known_links,
            require_release_notes: true,
            require_changelog: true,
            job: &job,
        };
        let result = run(ctx).await.unwrap();
        assert_eq!(result.release_body, body);
    }

    #[tokio::test]
    async fn test_max_iterations_exceeded() {
        let responses: Vec<TurnResponse> = (0..MAX_ITERATIONS + 1)
            .map(|i| TurnResponse {
                tool_calls: vec![ToolCall {
                    id: format!("call_{i}"),
                    name: "read_file".into(),
                    input: json!({"path": "f.txt"}),
                }],
                text: None,
                stop_reason: StopReason::ToolUse,
                usage: fake_usage(),
            })
            .collect();
        let client = MockLlmClient::new(responses);
        let job = Arc::new(ProgressJobBuilder::new().build());
        let tmp = std::env::temp_dir();
        let ctx = AgentContext {
            client: &client,
            system: "",
            user_message: "",
            tool_defs: vec![],
            repo_root: &tmp,
            forge: None,
            verify_links: false,
            known_links: &[],
            require_release_notes: true,
            require_changelog: true,
            job: &job,
        };
        let err = run(ctx).await.unwrap_err();
        assert!(matches!(err, Error::Llm(_)));
        assert!(err.to_string().contains("exceeded"));
    }
}
