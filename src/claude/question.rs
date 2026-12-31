//! Asks the `claude` program one question without any tools.

use std::io::{Read, Seek, Write};
use std::process::Stdio;

use tokio::io::{AsyncWriteExt, BufReader};
use tokio::sync::Notify;

use super::{ClaudeProgram, FINISH_LIMIT, Report, SILENCE_LIMIT, SilenceLimits, read_events};
use crate::error::{Error, Result};
use crate::llm::{Answer, Question};

impl ClaudeProgram {
    /// Checks the sign-in, once before any question.
    pub async fn ready(&self) -> Result<()> {
        self.check_sign_in().await
    }

    pub async fn ask(&self, question: &Question<'_>, stop_at_extra_usage: bool) -> Result<Answer> {
        // An empty working directory, so that no project instructions load.
        let work_dir = tempfile::tempdir()?;
        let mut system = tempfile::NamedTempFile::new()?;
        system.write_all(question.system.as_bytes())?;

        let mut stderr = tempfile::tempfile()?;

        let mut child = self
            .command()
            .args(["--print", "--verbose", "--output-format", "stream-json"])
            .args(["--model", &self.model])
            .args(["--effort", question.effort])
            .args(["--tools", "", "--setting-sources", ""])
            .args(["--strict-mcp-config", "--no-session-persistence"])
            .args(["--json-schema", &question.schema.to_string()])
            .arg("--system-prompt-file")
            .arg(system.path())
            .env("CLAUDE_CODE_MAX_OUTPUT_TOKENS", self.max_tokens.to_string())
            .env("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1")
            .current_dir(&work_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(stderr.try_clone()?)
            .spawn()
            .map_err(|e| self.start_error(e))?;
        let mut stdin = child.stdin.take().expect("stdin is piped");
        let stdout = child.stdout.take().expect("stdout is piped");

        let write = async {
            // An early exit shows in the events, so a closed pipe doesn't matter.
            let _ = stdin.write_all(question.text.as_bytes()).await;
            drop(stdin);
        };
        let limits = SilenceLimits {
            before: SILENCE_LIMIT,
            after: FINISH_LIMIT,
        };
        let never = Notify::new();
        let read = read_events(
            BufReader::new(stdout),
            stop_at_extra_usage,
            limits,
            &never,
            || false,
        );
        tokio::pin!(write, read);
        let mut report = tokio::select! {
            report = &mut read => report,
            () = &mut write => read.await,
        }?;
        drop(child);
        if !report.finished {
            // The model doesn't write there, only `claude` itself.
            stderr.rewind()?;
            let mut bytes = Vec::new();
            stderr.take(2000).read_to_end(&mut bytes)?;
            report.text = String::from_utf8_lossy(&bytes).trim().to_string();
        }
        answer(report)
    }
}

fn answer(report: Report) -> Result<Answer> {
    let given = |value| {
        Ok(Answer {
            value,
            usage: report.usage.clone(),
        })
    };
    if let Some(reason) = report.limit() {
        return Err(Error::LimitReached(reason));
    }
    if report.stop_reason.as_deref() == Some("refusal") {
        return given(Err("the model refused to read it".into()));
    }
    if report.succeeded()
        && let Some(value) = report.structured.clone()
    {
        return given(Ok(value));
    }
    match report.error.as_deref() {
        Some("max_output_tokens") => given(Err("the model's answer was too long".into())),
        // The text comes from the API or from `claude`, not from the model.
        Some(kind) => Err(Error::Llm(format!(
            "`claude` failed ({kind}): {}",
            report.text.trim()
        ))),
        None if report.finished => given(Err("the model gave no valid answer".into())),
        None => Err(Error::Llm(format!(
            "`claude` stopped without an answer: {}",
            report.text
        ))),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn report(events: &[serde_json::Value]) -> Report {
        let mut report = Report::default();
        events.iter().for_each(|event| report.apply(event));
        report
    }

    #[test]
    fn a_structured_answer_is_used() {
        let result = json!({ "type": "result", "subtype": "success", "is_error": false,
            "stop_reason": "tool_use", "result": "{}", "structured_output": { "files": [] },
            "usage": { "input_tokens": 3, "output_tokens": 4 } });
        let answer = answer(report(&[result])).unwrap();
        assert_eq!(answer.value.unwrap(), json!({ "files": [] }));
        assert_eq!(answer.usage.output_tokens, 4);
    }

    #[test]
    fn a_refusal_is_no_error() {
        let result = json!({ "type": "result", "subtype": "success", "is_error": true,
            "stop_reason": "refusal", "result": "secret finding" });
        let reason = answer(report(&[result])).unwrap().value.unwrap_err();
        assert_eq!(reason, "the model refused to read it");
    }

    #[test]
    fn text_of_the_model_is_never_in_an_error() {
        let text = json!({ "type": "assistant", "message": {} });
        let result = json!({ "type": "result", "subtype": "success", "is_error": false,
            "result": "secret finding" });
        let reason = answer(report(&[text, result])).unwrap().value;
        assert_eq!(reason.unwrap_err(), "the model gave no valid answer");
    }

    #[test]
    fn a_failed_sign_in_is_an_error() {
        let event = json!({ "type": "assistant", "error": "authentication_failed" });
        let result = json!({ "type": "result", "subtype": "success", "is_error": true,
            "result": "Not logged in" });
        let err = answer(report(&[event, result])).unwrap_err();
        assert!(matches!(err, Error::Llm(text) if text.contains("Not logged in")));
    }
}
