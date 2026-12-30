pub mod anthropic;
pub mod anthropic_auth;
pub mod openai;

use serde::Deserialize;
use strum::{Display, EnumString};

use crate::llm::LlmClient;

#[derive(Debug, Clone, PartialEq, EnumString, Display, Deserialize)]
#[strum(serialize_all = "lowercase")]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    Anthropic,
    #[strum(serialize = "openai")]
    #[serde(rename = "openai")]
    OpenAI,
}

/// Auto-detect provider from model name: `claude*` → Anthropic, everything else → OpenAI.
pub fn detect_provider(model: &str) -> Provider {
    if model.starts_with("claude") {
        Provider::Anthropic
    } else {
        Provider::OpenAI
    }
}

/// Settings that only apply to the OpenAI provider.
#[derive(Debug, Default)]
pub struct OpenAiOptions<'a> {
    pub headers: &'a [String],
    pub api: openai::OpenAiApi,
    pub reasoning: openai::OpenAiReasoning,
}

/// `api_key` is only used by the OpenAI provider; Anthropic resolves its own
/// credentials (an API key, workload identity federation, a bearer token or the
/// Claude Console login).
pub async fn build_client(
    provider: &Provider,
    api_key: String,
    model: String,
    max_tokens: u32,
    base_url: Option<String>,
    openai_opts: OpenAiOptions<'_>,
) -> crate::error::Result<Box<dyn LlmClient>> {
    Ok(match provider {
        Provider::Anthropic => {
            let base = base_url.unwrap_or_else(|| "https://api.anthropic.com".into());
            if !openai_opts.headers.is_empty() {
                return Err(crate::error::Error::Llm(
                    "--header only applies to the OpenAI provider".into(),
                ));
            }
            let auth = anthropic_auth::AnthropicAuth::from_env(&base).await?;
            Box::new(anthropic::AnthropicProvider::new(
                auth, model, max_tokens, base,
            ))
        }
        Provider::OpenAI => {
            let base = base_url.unwrap_or_else(|| "https://api.openai.com/v1".into());
            Box::new(
                openai::OpenAIProvider::new(api_key, model, max_tokens, base)
                    .with_headers(openai_opts.headers)?
                    .with_api(openai_opts.api)
                    .with_reasoning(openai_opts.reasoning),
            )
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_detect_provider_claude() {
        assert_eq!(detect_provider("claude-opus-5-6"), Provider::Anthropic);
        assert_eq!(
            detect_provider("claude-sonnet-4-5-20250929"),
            Provider::Anthropic
        );
    }

    #[test]
    fn test_detect_provider_non_claude() {
        assert_eq!(detect_provider("gpt-4"), Provider::OpenAI);
        assert_eq!(detect_provider("llama-3"), Provider::OpenAI);
    }
}
