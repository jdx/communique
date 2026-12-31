use std::path::Path;

use serde::Deserialize;

use crate::error::Result;
use crate::release::settings;

pub const DEFAULT_MAX_TOKENS: u32 = 16_384;
use crate::providers::Provider;

#[derive(Debug, Deserialize, Default)]
pub struct Config {
    pub system_extra: Option<String>,
    pub context: Option<String>,
    pub defaults: Option<Defaults>,
    #[serde(default)]
    pub packages: std::collections::BTreeMap<String, crate::workflow::Package>,
    #[serde(default)]
    pub rules: crate::workflow::Rules,
    /// Settings of the `release` commands.
    pub release: Option<crate::release::ReleaseConfig>,
    /// Settings of `review`, which reads them itself, from an earlier commit.
    pub review: Option<crate::review::ReviewConfig>,
}

#[derive(Debug, Deserialize, Default)]
pub struct Defaults {
    pub model: Option<String>,
    pub max_tokens: Option<u32>,
    /// Ways to pay for Claude models, in the order to try them.
    pub claude: Option<crate::claude::BillingOrder>,
    pub repo: Option<String>,
    /// Code host: "github" or "gitlab" (auto-detected when omitted).
    pub forge: Option<crate::forge::ForgeKind>,
    /// Web URL of a self-managed GitLab instance, e.g. "https://gitlab.example.com".
    pub forge_url: Option<String>,
    pub provider: Option<Provider>,
    pub base_url: Option<String>,
    /// OpenAI API: "auto", "chat-completions", or "responses".
    pub openai_api: Option<crate::providers::openai::OpenAiApi>,
    /// Reasoning-model handling: "auto", "always", or "never".
    pub openai_reasoning: Option<crate::providers::openai::OpenAiReasoning>,
    pub emoji: Option<bool>,
    pub verify_links: Option<bool>,
    pub match_style: Option<bool>,
    /// Put the description of every pull/merge request in the release into
    /// the first prompt, instead of leaving the model to fetch each one.
    pub prefetch_prs: Option<bool>,
}

/// The settings in [defaults], to notice others.
pub const DEFAULTS: &[&str] = &[
    "model",
    "max_tokens",
    "claude",
    "repo",
    "forge",
    "forge_url",
    "provider",
    "base_url",
    "openai_api",
    "openai_reasoning",
    "emoji",
    "verify_links",
    "match_style",
    "prefetch_prs",
];

const TEMPLATE: &str = r#"# Extra instructions appended to the system prompt.
# Use this to customize tone, style, or project-specific conventions.
#system_extra = ""

# Extra context included in every user prompt.
# Useful for project descriptions or recurring context.
#context = ""

[defaults]
#model = "claude-opus-5-6"
#max_tokens = 16384
#claude = ["api"]  # or "subscription" for the `claude` program; with both, the second takes over at a usage limit
#repo = "owner/repo"
#forge = "github"  # or "gitlab"; auto-detected from the git remote or GitLab CI
#forge_url = ""    # self-managed GitLab only, e.g. "https://gitlab.example.com"
#provider = "anthropic"
#base_url = ""
#openai_api = "auto"        # or "chat-completions" / "responses"
#openai_reasoning = "auto"  # or "always" / "never" for deployment names
#emoji = true
#verify_links = true
#match_style = true
#prefetch_prs = true  # false leaves the model to fetch PR descriptions one by one

# Only for `communique release start` and `communique release finish`.
#[release]
#version = "cargo"  # communique sets the version of a crate, or a command does:
#version_command = "./scripts/prepare-release"
#version_files = ["package.json"]  # for "tag" and "cargo"
#after_version = "mise run render"
#moving_tags = ["v{major}"]
#tag = "v{version}"
#title = "chore: release {version}"
#labels = []
#base = "main"      # default: the repository's default branch
#checks = ["test"]  # default: the checks that the branch requires
#every = "7d"             # for `release start --if-due`
#types = ["feat", "fix"]

# Only for `communique review`, which takes them from the previous release.
#[review]
#model = "claude-opus-5-6"
#claude = ["api"]  # default: `claude` in [defaults]
#max_cost = 10     # in dollars, at the prices of the Claude API
"#;

impl Config {
    pub fn load(repo_root: &Path) -> Result<Option<Config>> {
        let path = repo_root.join("communique.toml");
        Self::load_from(&path)
    }

    pub fn load_from(path: &Path) -> Result<Option<Config>> {
        if !path.exists() {
            return Ok(None);
        }
        let contents = xx::file::read_to_string(path)?;
        let source = settings::reader::Source {
            path: path.display().to_string(),
            text: contents.clone(),
        };
        for ignored in settings::ignored(&source) {
            log::warn!("{}: {ignored}", path.display());
        }
        if let Some(settings) = settings::read(source)? {
            crate::release::plan::check(&settings)?;
        }
        let mut config: Config = toml::from_str(&contents).map_err(|e| {
            let span = e.span().map(|s| s.into()).unwrap_or((0, 0).into());
            crate::error::Error::Toml {
                message: e.message().to_string(),
                src: jdx_err::Source::new(path.display().to_string(), contents.clone()),
                span,
            }
        })?;
        if let Some(release) = &mut config.release {
            release.use_old_tag_spelling();
        }
        config.validate()?;
        Ok(Some(config))
    }

    fn validate(&self) -> Result<()> {
        if let Some(release) = &self.release {
            release.validate()?;
        }
        if let Some(review) = &self.review {
            review.validate()?;
        }
        if let Some(defaults) = &self.defaults {
            if let Some(max_tokens) = defaults.max_tokens
                && max_tokens == 0
            {
                return Err(crate::error::Error::Config(
                    "max_tokens must be greater than 0".into(),
                ));
            }
            if let Some(repo) = &defaults.repo
                && (!repo.contains('/') || repo.starts_with('/') || repo.ends_with('/'))
            {
                return Err(crate::error::Error::Config(format!(
                    "invalid repo '{repo}' (expected 'owner/repo' or 'group/project' format)"
                )));
            }
        }
        Ok(())
    }

    pub fn template() -> &'static str {
        TEMPLATE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_load_missing_file() {
        let dir = tempfile::tempdir().unwrap();
        let result = Config::load(dir.path()).unwrap();
        assert!(result.is_none());
    }

    #[test]
    fn test_load_valid_config() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("communique.toml"),
            r#"
system_extra = "Be concise"
context = "A CLI tool"

[defaults]
model = "gpt-4"
emoji = false
openai_api = "responses"
openai_reasoning = "always"
"#,
        )
        .unwrap();
        let config = Config::load(dir.path()).unwrap().unwrap();
        assert_eq!(config.system_extra.as_deref(), Some("Be concise"));
        assert_eq!(config.context.as_deref(), Some("A CLI tool"));
        let defaults = config.defaults.unwrap();
        assert_eq!(defaults.model.as_deref(), Some("gpt-4"));
        assert_eq!(defaults.emoji, Some(false));
        assert_eq!(
            defaults.openai_api,
            Some(crate::providers::openai::OpenAiApi::Responses)
        );
        assert_eq!(
            defaults.openai_reasoning,
            Some(crate::providers::openai::OpenAiReasoning::Always)
        );
    }

    fn load(text: &str) -> Result<Config> {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("communique.toml"), text).unwrap();
        Ok(Config::load(dir.path())?.unwrap())
    }

    #[test]
    fn test_every_defaults_setting_is_known() {
        // The template has all of them, commented out.
        let section = TEMPLATE.split("[defaults]").nth(1).unwrap();
        for line in section.lines().take_while(|line| !line.starts_with("#[")) {
            if let Some((key, _)) = line.trim_start_matches(['#', ' ']).split_once(" = ") {
                assert!(DEFAULTS.contains(&key), "{key}");
            }
        }
    }

    #[test]
    fn test_unknown_settings_are_only_errors_with_format() {
        assert!(load("unknown = 1\n[defaults]\nother = 1\n").is_ok());
        assert!(load("unknown = 1\n[release]\nformat = 0\n").is_err());
        assert!(load("[release]\nformat = 0\n[defaults]\nother = 1\n").is_err());
        assert!(load("[build.tool]\ntype = \"rust\"\n").is_ok());
        assert!(load("[release]\nformat = 0\n[build.tool]\ntype = \"rust\"\n").is_err());
    }

    #[test]
    fn test_both_spellings_of_the_tag_give_the_same() {
        let old = load("[release]\ntag = \"tool-{version}\"\n").unwrap();
        let new = load("[release]\nformat = 0\ntag = \"tool-{{ version }}\"\n").unwrap();
        assert_eq!(old.release.unwrap().tag, new.release.unwrap().tag);
    }

    #[test]
    fn test_every_and_types_are_checked_without_format() {
        assert!(load("[release]\nevery = \"7d\"\ntypes = [\"feat\"]\n").is_ok());
        assert!(load("[release]\nevery = \"weekly\"\n").is_err());
        assert!(load("[release]\nversion = \"cargo\"\n").is_ok());
        assert!(load("[release]\nformat = 0\nversion = \"cargo\"\n").is_ok());
        assert!(load("[release]\nversion = \"npm\"\n").is_err());
        let suffix = "[release]\nversion = \"cargo\"\ntag = \"v{version}-release\"\n";
        assert!(load(suffix).is_err());
        let format = "[release]\nformat = 0\nversion = \"cargo\"\ntag = \"x-v{{ version }}\"\n";
        assert!(load(format).is_ok());
        for (tag, ok) in [
            ("x-{version}", true),
            ("{version}", true),
            ("v1.{version}", false),
            ("v1{version}", false),
            ("py3.12-{version}", false),
            ("py3.12-v{version}", true),
        ] {
            let config = format!("[release]\nversion = \"cargo\"\ntag = \"{tag}\"\n");
            assert_eq!(load(&config).is_ok(), ok, "{tag}");
        }
        assert!(load("[release]\nversion = \"cargo\"\nversion_command = \"x\"\n").is_err());
        assert!(load("[release]\ntypes = []\n").is_err());
        assert!(load("[release]\nif = \"days > 7\"\n").is_err());
    }

    #[test]
    fn test_load_invalid_toml() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("communique.toml"), "invalid {{{{").unwrap();
        let err = Config::load(dir.path());
        assert!(err.is_err());
    }

    #[test]
    fn test_template_is_valid_toml() {
        let config: Config = toml::from_str(Config::template()).unwrap();
        assert!(config.system_extra.is_none());
        assert!(Config::template().contains("#max_tokens = 16384"));
    }

    #[test]
    fn test_validate_max_tokens_zero() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("communique.toml"),
            "[defaults]\nmax_tokens = 0\n",
        )
        .unwrap();
        let err = Config::load(dir.path()).unwrap_err();
        assert!(err.to_string().contains("max_tokens"));
    }

    #[test]
    fn test_validate_invalid_provider() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("communique.toml"),
            "[defaults]\nprovider = \"gemini\"\n",
        )
        .unwrap();
        let err = Config::load(dir.path()).unwrap_err();
        assert!(err.to_string().contains("gemini"));
    }

    #[test]
    fn test_validate_invalid_repo() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("communique.toml"),
            "[defaults]\nrepo = \"noslash\"\n",
        )
        .unwrap();
        let err = Config::load(dir.path()).unwrap_err();
        assert!(err.to_string().contains("noslash"));
    }

    #[test]
    fn test_validate_valid_defaults() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("communique.toml"),
            "[defaults]\nmax_tokens = 4096\nprovider = \"openai\"\nrepo = \"jdx/communique\"\n",
        )
        .unwrap();
        let config = Config::load(dir.path()).unwrap().unwrap();
        let defaults = config.defaults.unwrap();
        assert_eq!(defaults.max_tokens, Some(4096));
        assert_eq!(defaults.provider, Some(crate::providers::Provider::OpenAI));
        assert_eq!(defaults.repo.as_deref(), Some("jdx/communique"));
    }

    #[test]
    fn test_load_gitlab_forge() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("communique.toml"),
            "[defaults]\nforge = \"gitlab\"\nforge_url = \"https://gitlab.example.com\"\nrepo = \"group/sub/proj\"\n",
        )
        .unwrap();
        let defaults = Config::load(dir.path()).unwrap().unwrap().defaults.unwrap();
        assert_eq!(defaults.forge, Some(crate::forge::ForgeKind::GitLab));
        assert_eq!(
            defaults.forge_url.as_deref(),
            Some("https://gitlab.example.com")
        );
    }
}
