use jdx_err::Diagnostic;
use thiserror::Error;

#[derive(Debug, Error, Diagnostic)]
pub enum Error {
    #[error("git error: {0}")]
    Git(String),

    #[error("GitHub API error: {0}")]
    GitHub(String),

    #[error("release site: {0}")]
    Site(String),

    #[error("GitLab API error: {0}")]
    GitLab(String),

    #[error("LLM API error: {0}")]
    Llm(String),

    /// A limit that lasts, such as used-up credits or a plan's weekly limit,
    /// unlike a rate limit that ends within moments.
    #[error("LLM API error: {0}")]
    LimitReached(String),

    #[error("tool error: {0}")]
    Tool(String),

    #[error("signing error: {0}")]
    Sign(String),

    #[error("parse error: {0}")]
    Parse(String),

    #[error("config error: {0}")]
    Config(String),

    /// Crates or a release may be public already. The text says what is.
    #[error("{0}")]
    Publish(String),

    #[error("{message}")]
    #[diagnostic()]
    Toml {
        message: String,
        #[source_code]
        src: jdx_err::Source,
        #[label("{message}")]
        span: jdx_err::Span,
    },

    /// A setting of `communique.toml` that is unknown or doesn't make sense.
    #[error("{message}")]
    #[diagnostic(help("{help}"))]
    Setting {
        message: String,
        help: String,
        #[source_code]
        src: jdx_err::Source,
        #[label("here")]
        span: jdx_err::Span,
    },

    #[error("submit_release_notes was malformed {attempts} times")]
    #[diagnostic(
        code(communique::malformed_submission),
        help(
            "The model could not produce a valid submit_release_notes tool call. Problems:\n  - {reasons}\n\nCheck that the model is producing non-empty string values for every field requested by the submit_release_notes schema. If the response reached max_tokens, increase --max-tokens or defaults.max_tokens."
        )
    )]
    MalformedSubmission {
        attempts: usize,
        reasons: String,
        #[source_code]
        src: jdx_err::Source,
        #[label("received input")]
        span: jdx_err::Span,
    },

    #[error(transparent)]
    Reqwest(#[from] reqwest::Error),

    #[error(transparent)]
    Io(#[from] std::io::Error),

    #[error(transparent)]
    Json(#[from] serde_json::Error),

    #[error(transparent)]
    Xx(#[from] xx::XXError),
}

pub type Result<T> = std::result::Result<T, Error>;

#[cfg(test)]
mod tests {
    use jdx_err::{ColorChoice, IntoDiagnostic, Mode, Renderer};

    use super::*;

    #[test]
    fn toml_error_renders_source_span_and_label() {
        let src = "invalid = [toml\n";
        let err: Result<()> = Err(Error::Toml {
            message: "expected `]`".into(),
            src: jdx_err::Source::new("communique.toml", src),
            span: (10, 5).into(),
        });
        let report = err.into_diagnostic().unwrap_err();

        for mode in [Mode::Friendly, Mode::Verbose] {
            let rendered = Renderer::new()
                .color(ColorChoice::Never)
                .mode(mode)
                .render(&report);
            assert!(
                rendered.contains("communique.toml"),
                "mode={mode:?}:\n{rendered}"
            );
            assert!(
                rendered.contains("invalid = [toml"),
                "mode={mode:?}:\n{rendered}"
            );
            assert!(
                rendered.contains("expected `]`"),
                "mode={mode:?}:\n{rendered}"
            );
        }
    }

    #[test]
    fn malformed_submission_renders_code_source_label_and_help() {
        let received = r#"{"changelog": ""}"#;
        let err: Result<()> = Err(Error::MalformedSubmission {
            attempts: 3,
            reasons: "missing field `release_title`".into(),
            src: jdx_err::Source::new("last submit_release_notes input", received),
            span: (0, received.len()).into(),
        });
        let report = err.into_diagnostic().unwrap_err();

        for mode in [Mode::Friendly, Mode::Verbose] {
            let rendered = Renderer::new()
                .color(ColorChoice::Never)
                .mode(mode)
                .render(&report);
            assert!(
                rendered.contains("communique::malformed_submission"),
                "mode={mode:?}:\n{rendered}"
            );
            assert!(
                rendered.contains("last submit_release_notes input"),
                "mode={mode:?}:\n{rendered}"
            );
            assert!(rendered.contains(received), "mode={mode:?}:\n{rendered}");
            assert!(
                rendered.contains("received input"),
                "mode={mode:?}:\n{rendered}"
            );
            assert!(
                rendered.contains("missing field `release_title`"),
                "mode={mode:?}:\n{rendered}"
            );
        }
    }
}
