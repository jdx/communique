use std::future::Future;
use std::pin::Pin;

use serde_json::Value;

use crate::error::Result;

#[derive(Debug, Clone)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub input: Value,
}

#[derive(Debug, Clone)]
pub struct ToolResult {
    pub tool_call_id: String,
    pub content: String,
    pub is_error: bool,
}

#[derive(Debug, Clone)]
pub struct ToolDefinition {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
}

#[derive(Debug, Clone, Default)]
pub struct Usage {
    /// Prompt tokens billed at the full input price (excludes cached tokens).
    pub input_tokens: u32,
    pub output_tokens: u32,
    /// Prompt tokens written to the provider's prompt cache.
    pub cache_creation_input_tokens: u32,
    /// Prompt tokens served from the provider's prompt cache.
    pub cache_read_input_tokens: u32,
}

impl Usage {
    /// Every prompt token sent, whether or not it was served from cache.
    pub fn total_input_tokens(&self) -> u32 {
        self.input_tokens + self.cache_creation_input_tokens + self.cache_read_input_tokens
    }
}

impl std::ops::AddAssign for Usage {
    fn add_assign(&mut self, other: Self) {
        self.input_tokens += other.input_tokens;
        self.output_tokens += other.output_tokens;
        self.cache_creation_input_tokens += other.cache_creation_input_tokens;
        self.cache_read_input_tokens += other.cache_read_input_tokens;
    }
}

/// Opaque conversation state — each provider stores messages in its native format.
#[derive(Debug)]
pub struct Conversation {
    pub messages: Vec<Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum StopReason {
    ToolUse,
    EndTurn,
    MaxTokens,
    Unknown,
}

#[derive(Debug)]
pub struct TurnResponse {
    pub tool_calls: Vec<ToolCall>,
    pub text: Option<String>,
    pub stop_reason: StopReason,
    pub usage: Usage,
}

/// One question that needs no tools, with an answer in a given form.
pub struct Question<'a> {
    pub system: &'a str,
    pub text: &'a str,
    /// JSON schema of the answer.
    pub schema: &'a Value,
    pub effort: &'a str,
}

#[derive(Debug)]
pub struct Answer {
    /// The answer, or why the model gave none, for example because it refused.
    pub value: std::result::Result<Value, String>,
    pub usage: Usage,
}

pub trait LlmClient: Send + Sync {
    fn new_conversation(&self, user_message: &str) -> Conversation;
    fn append_tool_results(&self, conversation: &mut Conversation, results: &[ToolResult]);
    fn send_turn<'a>(
        &'a self,
        system: &'a str,
        conversation: &'a mut Conversation,
        tools: &'a [ToolDefinition],
    ) -> Pin<Box<dyn Future<Output = Result<TurnResponse>> + Send + 'a>>;
}
