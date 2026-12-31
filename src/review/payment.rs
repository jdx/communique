//! Asks the model, and goes on with the next way to pay at a lasting limit.

use std::collections::BTreeSet;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use tokio::sync::OnceCell;

use crate::claude::{Billing, BillingOrder, ClaudeProgram};
use crate::error::{Error, Result};
use crate::llm::{Answer, Question, Usage};
use crate::providers::anthropic::AnthropicProvider;
use crate::providers::anthropic_auth::AnthropicAuth;

const API: &str = "https://api.anthropic.com";
/// Room for the answer and the thoughts before it.
const MAX_TOKENS: u32 = 32_000;

/// Dollars for a million tokens, read and written.
/// <https://platform.claude.com/docs/en/about-claude/pricing>
fn prices(model: &str) -> (f64, f64) {
    let is = |names: &[&str]| names.iter().any(|name| model.contains(name));
    if is(&["fable-5-2", "mythos-5-2"]) {
        (8.0, 40.0)
    } else if is(&["opus-5-5", "opus-5-6"]) {
        (4.0, 20.0)
    } else if is(&["opus-5", "opus-4-5", "opus-4-6", "opus-4-7", "opus-4-8"]) {
        (5.0, 25.0)
    } else if is(&["sonnet-5"]) {
        (2.0, 10.0)
    } else if is(&["sonnet"]) {
        (3.0, 15.0)
    } else if is(&["haiku-5-5"]) {
        // For questions of up to 100,000 tokens, and parts are smaller.
        (0.1, 0.5)
    } else if is(&["haiku-4-5"]) {
        (1.0, 5.0)
    } else if is(&["opus-4"]) {
        (15.0, 75.0)
    } else {
        // Models that this version doesn't know. Rather too much than too little.
        (10.0, 50.0)
    }
}

pub fn cost(model: &str, usage: &Usage) -> f64 {
    let (input, output) = prices(model);
    let read = f64::from(usage.input_tokens)
        + 1.25 * f64::from(usage.cache_creation_input_tokens)
        + 0.1 * f64::from(usage.cache_read_input_tokens);
    (read * input + f64::from(usage.output_tokens) * output) / 1e6
}

/// What a question with this many bytes costs, with a usual answer and with the
/// longest one that is allowed.
pub fn estimate(model: &str, bytes: usize) -> (f64, f64) {
    let with = |output_tokens| {
        let usage = Usage {
            input_tokens: (bytes as f64 / 2.5) as u32,
            output_tokens,
            ..Usage::default()
        };
        cost(model, &usage)
    };
    (with(6000), with(MAX_TOKENS))
}

pub struct Payment {
    model: String,
    base_url: String,
    order: Vec<Billing>,
    /// The one that pays now. All parts change to the next one together.
    current: AtomicUsize,
    api: OnceCell<AnthropicProvider>,
    program: OnceCell<ClaudeProgram>,
    used: Mutex<BTreeSet<&'static str>>,
}

impl Payment {
    pub fn new(model: String, order: Option<&BillingOrder>, base_url: Option<String>) -> Self {
        Self {
            model,
            base_url: base_url.unwrap_or_else(|| API.into()),
            order: order.map_or_else(|| vec![Billing::Api], |order| order.iter().collect()),
            current: AtomicUsize::new(0),
            api: OnceCell::new(),
            program: OnceCell::new(),
            used: Mutex::default(),
        }
    }

    /// The ways to pay that gave an answer.
    pub fn used(&self) -> Vec<&'static str> {
        let used = self.used.lock().expect("no panics");
        used.iter().copied().collect()
    }

    async fn ask_with(&self, place: usize, question: &Question<'_>) -> Result<Answer> {
        match self.order[place] {
            Billing::Api => {
                let provider = self.api.get_or_try_init(|| async {
                    let auth = AnthropicAuth::from_env(&self.base_url).await?;
                    let (model, url) = (self.model.clone(), self.base_url.clone());
                    Ok::<_, Error>(AnthropicProvider::new(auth, model, MAX_TOKENS, url))
                });
                provider.await?.ask(question).await
            }
            Billing::Subscription => {
                let program = self.program.get_or_try_init(|| async {
                    let program = ClaudeProgram {
                        command: "claude".into(),
                        model: self.model.clone(),
                        max_tokens: MAX_TOKENS,
                    };
                    program.ready().await?;
                    Ok::<_, Error>(program)
                });
                let has_next = place + 1 < self.order.len();
                program.await?.ask(question, has_next).await
            }
        }
    }

    pub async fn ask(&self, question: &Question<'_>) -> Result<Answer> {
        loop {
            let place = self.current.load(Ordering::SeqCst);
            let billing = self.order[place];
            let reason = match self.ask_with(place, question).await {
                Err(Error::LimitReached(reason)) => reason,
                answer => {
                    if answer.is_ok() {
                        let mut used = self.used.lock().expect("no panics");
                        used.insert(billing.description());
                    }
                    return answer;
                }
            };
            let Some(next) = self.order.get(place + 1) else {
                return Err(Error::LimitReached(reason));
            };
            // Other parts may have found out at the same time.
            let changed =
                self.current
                    .compare_exchange(place, place + 1, Ordering::SeqCst, Ordering::SeqCst);
            if changed.is_ok() {
                log::warn!(
                    "{} limit reached ({reason}); going on with the {}",
                    billing.description(),
                    next.description()
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_models_have_their_prices() {
        assert_eq!(prices("claude-opus-5-6"), (4.0, 20.0));
        assert_eq!(prices("claude-opus-4-1"), (15.0, 75.0));
        assert_eq!(prices("claude-sonnet-5-6"), (2.0, 10.0));
        assert_eq!(prices("claude-newer-9"), (10.0, 50.0));
        let usage = Usage {
            input_tokens: 1_000_000,
            output_tokens: 100_000,
            ..Usage::default()
        };
        assert_eq!(cost("claude-opus-5-6", &usage), 6.0);
    }
}
