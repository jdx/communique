use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use clx::progress::{ProgressJob, ProgressJobBuilder, ProgressStatus};
use jdx_err::IntoDiagnostic;
use log::info;

use crate::claude::{Billing, BillingOrder, ClaudeContext, ClaudeProgram};
use crate::config::Defaults;
use crate::forge::{self, ForgeClient, ForgeKind};
use crate::llm::LlmClient;
use crate::output::ParsedOutput;
use crate::providers::openai::{OpenAiApi, OpenAiReasoning};
use crate::providers::{self, Provider};
use crate::{agent, config, git, prompt, tools};

pub struct GenerateOptions {
    pub tag: String,
    pub workflow: crate::workflow::WorkflowOptions,
    pub prev_tag: Option<String>,
    pub github_release: bool,
    pub gitlab_release: bool,
    pub changelog: bool,
    pub concise: bool,
    pub dry_run: bool,
    pub repo: Option<String>,
    pub model: Option<String>,
    pub max_tokens: Option<u32>,
    pub claude: Option<BillingOrder>,
    pub provider: Option<Provider>,
    pub base_url: Option<String>,
    pub headers: Vec<String>,
    pub openai_api: Option<OpenAiApi>,
    pub openai_reasoning: Option<OpenAiReasoning>,
    pub output: Option<PathBuf>,
    pub config: Option<PathBuf>,
}

/// A way to reach the model.
enum Source {
    Api(Box<dyn LlmClient>),
    /// Resolves the API credentials only when it is needed.
    ApiFallback(ClientSettings),
    Subscription(ClaudeProgram),
}

impl Source {
    fn billing(&self) -> Billing {
        match self {
            Source::Api(_) | Source::ApiFallback(_) => Billing::Api,
            Source::Subscription(_) => Billing::Subscription,
        }
    }
}

struct ClientSettings {
    provider: Provider,
    api_key: String,
    model: String,
    max_tokens: u32,
    base_url: Option<String>,
    headers: Vec<String>,
    openai_api: OpenAiApi,
    openai_reasoning: OpenAiReasoning,
}

impl ClientSettings {
    async fn build(&self) -> crate::error::Result<Box<dyn LlmClient>> {
        providers::build_client(
            &self.provider,
            self.api_key.clone(),
            self.model.clone(),
            self.max_tokens,
            self.base_url.clone(),
            providers::OpenAiOptions {
                headers: &self.headers,
                api: self.openai_api,
                reasoning: self.openai_reasoning,
            },
        )
        .await
    }

    /// The order only applies to Claude models. Without one, nothing but the
    /// API is used.
    async fn sources(self, order: Option<&BillingOrder>) -> crate::error::Result<Vec<Source>> {
        let Some(order) = order.filter(|_| self.provider == Provider::Anthropic) else {
            return Ok(vec![Source::Api(self.build().await?)]);
        };
        let program = ClaudeProgram {
            command: "claude".into(),
            model: self.model.clone(),
            max_tokens: self.max_tokens,
        };
        let mut settings = Some(self);
        let mut sources = Vec::new();
        for billing in order.iter() {
            sources.push(match (billing, settings.take()) {
                (Billing::Subscription, rest) => {
                    settings = rest;
                    Source::Subscription(program.clone())
                }
                (Billing::Api, Some(settings)) if sources.is_empty() => {
                    Source::Api(settings.build().await?)
                }
                (Billing::Api, Some(settings)) => Source::ApiFallback(settings),
                (Billing::Api, None) => continue,
            });
        }
        Ok(sources)
    }
}

struct Context {
    repo_root: PathBuf,
    repo: forge::Repo,
    tag: String,
    target_commit: String,
    prev_tag: String,
    /// Ways to reach the model, in the order to try them.
    sources: Vec<Source>,
    defaults: Defaults,
    workflow: crate::workflow::WorkflowOptions,
    rules: crate::workflow::Rules,
    system_extra: Option<String>,
    context: Option<String>,
    forge_client: Option<ForgeClient>,
}

impl Context {
    fn is_unreleased_head(&self) -> bool {
        self.tag == "HEAD"
    }

    fn display_tag(&self) -> &str {
        if self.is_unreleased_head() {
            "Unreleased"
        } else {
            &self.tag
        }
    }
}

impl GenerateOptions {
    /// Whether the notes will be written to a GitHub or GitLab release.
    fn publishes_release(&self) -> bool {
        self.github_release || self.gitlab_release
    }

    fn release_flag(&self) -> &'static str {
        if self.gitlab_release {
            "--gitlab-release"
        } else {
            "--github-release"
        }
    }
}

fn validate_generate_options(opts: &GenerateOptions) -> jdx_err::Result<()> {
    if opts.github_release && opts.gitlab_release {
        return Err(jdx_err::err!(
            "--github-release and --gitlab-release cannot be combined"
        ));
    }
    if opts.publishes_release() && opts.tag == "HEAD" {
        return Err(jdx_err::err!(
            "{} cannot be used with HEAD because HEAD is an unreleased changelog target. Use --changelog, or generate notes for a real tag.",
            opts.release_flag()
        ));
    }

    Ok(())
}

fn resolve_base_url(
    opts: &GenerateOptions,
    defaults: &Defaults,
    provider: &Provider,
    openai_base_url: Option<String>,
) -> Option<String> {
    opts.base_url
        .clone()
        .filter(|url| !url.is_empty())
        .or_else(|| defaults.base_url.clone().filter(|url| !url.is_empty()))
        .or_else(|| openai_base_url.filter(|url| *provider == Provider::OpenAI && !url.is_empty()))
}

fn resolve_model(opts: &GenerateOptions, defaults: &Defaults) -> String {
    opts.model
        .clone()
        .or(defaults.model.clone())
        .unwrap_or_else(|| "claude-opus-5-6".into())
}

fn release_title_description<'a>(title: &'a str, label: &str) -> Option<&'a str> {
    let rest = title.strip_prefix(label)?;
    if rest.chars().next().is_some_and(char::is_alphanumeric) {
        return None;
    }

    let trimmed = rest.trim_start_matches(|c: char| !c.is_alphanumeric());
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

fn normalize_release_title(title: String, display_tag: &str, raw_tag: &str) -> String {
    let tag_prefix = format!("{display_tag}: ");
    if title.starts_with(&tag_prefix) {
        return title;
    }

    if raw_tag != display_tag && (title.trim() == raw_tag || title.trim() == display_tag) {
        return format!("{display_tag}: changes");
    }

    let description = release_title_description(&title, display_tag)
        .or_else(|| {
            if raw_tag == display_tag {
                None
            } else {
                release_title_description(&title, raw_tag)
            }
        })
        .unwrap_or(title.as_str());

    format!("{display_tag}: {description}")
}

pub async fn run(mut opts: GenerateOptions) -> jdx_err::Result<()> {
    let root = git::repo_root()?;
    let config = match &opts.config {
        Some(path) => config::Config::load_from(path).into_diagnostic()?,
        None => config::Config::load(&root).into_diagnostic()?,
    }
    .unwrap_or_default();
    opts.workflow.resolve(&config)?;
    validate_generate_options(&opts)?;

    let job = ProgressJobBuilder::new()
        .body("{{spinner()}} {{message | flex}}")
        .prop("message", "Discovering repository...")
        .start();

    let ctx = gather_context(&opts, &job).await?;
    let include_changelog = opts.changelog || opts.concise || opts.workflow.draft.is_some();
    let include_release_notes =
        opts.publishes_release() || !opts.concise || opts.workflow.draft.is_some();
    let mut parsed = generate_notes(
        &ctx,
        opts.dry_run,
        include_release_notes,
        include_changelog,
        &job,
    )
    .await?;

    // Normalize release title to "label: description" format.
    // The LLM may include the tag with a different separator (e.g. "v1.0.0 (title)"
    // or "v1.0.0 - title"), so we check for the exact "label: " prefix.
    if include_release_notes {
        let display_tag = ctx.display_tag();
        parsed.release_title = normalize_release_title(parsed.release_title, display_tag, &ctx.tag);
    }

    if let Some(path) = &opts.workflow.review_report {
        xx::file::write(
            path,
            parsed.review.markdown(&ctx.repo, &ctx.prev_tag, &ctx.tag),
        )?;
    }
    if let Some(path) = &opts.workflow.migration_guide {
        if parsed.review.migration_guide.trim().is_empty() {
            return Err(jdx_err::err!(
                "The model did not return the requested migration guide; no release was published."
            ));
        }
        xx::file::write(path, &parsed.review.migration_guide)?;
    }
    if let Some(path) = &opts.workflow.draft {
        crate::workflow::Draft::new(
            &ctx.repo,
            &ctx.tag,
            &ctx.prev_tag,
            &ctx.target_commit,
            &parsed,
            opts.workflow.preserve_sections,
        )
        .write(path)?;
    }
    publish(&opts, &ctx, &parsed, &job).await?;

    if opts.changelog {
        update_changelog(&ctx, &parsed, opts.dry_run, &job).await?;
    }

    job.set_status(ProgressStatus::Done);
    job.prop("message", "Done");
    clx::progress::flush();

    let u = &parsed.usage;
    let input = u.total_input_tokens();
    eprintln!(
        "Tokens: {} input + {} output = {} total",
        input,
        u.output_tokens,
        input + u.output_tokens
    );
    if u.cache_read_input_tokens > 0 || u.cache_creation_input_tokens > 0 {
        eprintln!(
            "Prompt cache: {} tokens read, {} written",
            u.cache_read_input_tokens, u.cache_creation_input_tokens
        );
    }

    let text = if opts.concise {
        parsed.changelog.clone()
    } else {
        format!("# {}\n\n{}", parsed.release_title, parsed.release_body)
    };

    if let Some(path) = &opts.output {
        xx::file::write(path, &text)?;
    } else {
        println!("{text}");
    }

    Ok(())
}

async fn gather_context(
    opts: &GenerateOptions,
    job: &Arc<ProgressJob>,
) -> jdx_err::Result<Context> {
    let repo_root = git::repo_root()?;
    info!("repo root: {}", repo_root.display());

    let config = match &opts.config {
        Some(path) => config::Config::load_from(path).into_diagnostic()?,
        None => config::Config::load(&repo_root).into_diagnostic()?,
    }
    .unwrap_or_default();
    let defaults = config.defaults.unwrap_or_default();

    let model = resolve_model(opts, &defaults);
    let max_tokens = opts
        .max_tokens
        .or(defaults.max_tokens)
        .unwrap_or(config::DEFAULT_MAX_TOKENS);
    let repo = forge::resolve_repo(
        forge::RepoSettings {
            repo: opts.repo.clone().or(defaults.repo.clone()),
            forge: defaults.forge,
            forge_url: defaults.forge_url.clone(),
            remote_url: git::remote_url(&repo_root),
        },
        |name| std::env::var(name).ok(),
    )?;
    info!("repo: {} on {}", repo.path, repo.kind.name());
    let forge_token = std::env::var(repo.kind.token_var())
        .ok()
        .filter(|t| !t.is_empty());
    let expected_flag = match repo.kind {
        ForgeKind::GitHub => "--github-release",
        ForgeKind::GitLab => "--gitlab-release",
    };
    if opts.publishes_release() && opts.release_flag() != expected_flag {
        return Err(jdx_err::err!(
            "{} cannot be used because {} is hosted on {}; use {expected_flag}",
            opts.release_flag(),
            repo.path,
            repo.kind.name()
        ));
    }
    if opts.publishes_release() && forge_token.is_none() {
        let message = format!("{} is required for {expected_flag}", repo.kind.token_var());
        return Err(match repo.kind {
            ForgeKind::GitHub => crate::error::Error::GitHub(message),
            ForgeKind::GitLab => crate::error::Error::GitLab(message),
        }
        .into());
    }

    // Determine provider
    let provider = opts
        .provider
        .clone()
        .or(defaults.provider.clone())
        .unwrap_or_else(|| providers::detect_provider(&model));
    info!("provider: {provider:?}, model: {model}");

    // Anthropic credentials are resolved by `build_client`.
    let api_key = match &provider {
        Provider::Anthropic => String::new(),
        Provider::OpenAI => std::env::var("OPENAI_API_KEY")
            .or_else(|_| std::env::var("LLM_API_KEY"))
            .unwrap_or_default(),
    };

    let base_url = resolve_base_url(
        opts,
        &defaults,
        &provider,
        std::env::var("OPENAI_BASE_URL").ok(),
    );

    let sources = ClientSettings {
        provider,
        api_key,
        model,
        max_tokens,
        base_url,
        headers: opts.headers.clone(),
        openai_api: opts.openai_api.or(defaults.openai_api).unwrap_or_default(),
        openai_reasoning: opts
            .openai_reasoning
            .or(defaults.openai_reasoning)
            .unwrap_or_default(),
    }
    .sources(opts.claude.as_ref().or(defaults.claude.as_ref()))
    .await?;

    let prev_tag = match &opts.prev_tag {
        Some(t) => t.clone(),
        None => git::previous_tag_filtered(
            &repo_root,
            &opts.tag,
            opts.workflow.tag_pattern.as_deref(),
            opts.workflow.channel.unwrap_or_default(),
            |tags| {
                let release = config.release.as_ref();
                release.map_or_else(HashSet::new, |release| release.moving_tag_names(tags))
            },
        )?,
    };
    eprintln!("Release range: {prev_tag}..{}", opts.tag);
    // Validate an explicit baseline before any model request.
    git::verify_ref(&repo_root, &prev_tag)?;

    job.prop(
        "message",
        &format!("Reading git log {prev_tag}..{}...", opts.tag),
    );

    let forge_client = forge_token
        .map(|token| ForgeClient::new(&repo, token))
        .transpose()?;

    let target_commit = git::resolve_ref(&repo_root, &opts.tag)?;
    Ok(Context {
        repo_root,
        repo,
        tag: opts.tag.clone(),
        target_commit,
        prev_tag,
        sources,
        defaults,
        workflow: opts.workflow.clone(),
        rules: config.rules,
        system_extra: config.system_extra,
        context: config.context,
        forge_client,
    })
}

async fn generate_notes(
    ctx: &Context,
    dry_run: bool,
    include_release_notes: bool,
    include_changelog: bool,
    job: &Arc<ProgressJob>,
) -> jdx_err::Result<ParsedOutput> {
    let raw_log = git::log_between_paths(
        &ctx.repo_root,
        &ctx.prev_tag,
        &ctx.target_commit,
        &ctx.workflow.paths,
    )?;
    let (change_refs, confirmed_refs) = change_refs(ctx, &raw_log).await?;
    let mut rule_change_requests = std::collections::BTreeMap::new();
    let (git_log, excluded, rule_context) =
        apply_rules(ctx, &raw_log, &change_refs, &mut rule_change_requests).await?;
    let pr_numbers = match ctx.repo.kind {
        ForgeKind::GitHub => git::extract_pr_numbers(&git_log),
        ForgeKind::GitLab => {
            let mut numbers = Vec::new();
            for line in git_log.lines() {
                let sha = line.split_whitespace().next().unwrap_or_default();
                for n in change_refs.get(sha).into_iter().flatten() {
                    if !numbers.contains(n) {
                        numbers.push(*n);
                    }
                }
            }
            numbers
        }
    };
    // Commit credits identify GitHub users from their noreply addresses.
    let commit_credits: Vec<git::CommitCredit> = if ctx.repo.kind == ForgeKind::GitHub {
        git::commit_credits(
            &ctx.repo_root,
            &ctx.prev_tag,
            &ctx.target_commit,
            &ctx.workflow.paths,
        )?
        .into_iter()
        .filter(|(hash, _)| {
            git_log
                .lines()
                .any(|line| line.split_whitespace().next() == Some(hash.as_str()))
        })
        .collect()
    } else {
        vec![]
    };
    info!(
        "found {} commits, {} PRs",
        git_log.lines().count(),
        pr_numbers.len()
    );

    let change_requests = match &ctx.forge_client {
        Some(forge) if ctx.defaults.prefetch_prs.unwrap_or(true) && !pr_numbers.is_empty() => {
            job.prop(
                "message",
                &format!("Fetching {} descriptions...", pr_numbers.len()),
            );
            prefetch_change_requests(
                forge,
                &pr_numbers,
                rule_change_requests,
                PREFETCH_TIME_LIMIT,
            )
            .await
        }
        _ => vec![],
    };

    job.prop("message", "Fetching existing release context...");
    let changelog_entry = if ctx.is_unreleased_head() {
        read_unreleased_section_at(
            &ctx.repo_root.join(
                ctx.workflow
                    .changelog_path
                    .as_deref()
                    .unwrap_or(Path::new("CHANGELOG.md")),
            ),
        )?
    } else {
        read_changelog_entry_at(
            &ctx.repo_root.join(
                ctx.workflow
                    .changelog_path
                    .as_deref()
                    .unwrap_or(Path::new("CHANGELOG.md")),
            ),
            &ctx.tag,
        )
    };

    // Fetch existing release and recent releases in parallel
    let match_style = ctx.defaults.match_style.unwrap_or(true);
    let (existing_release, recent_releases) = if let Some(gh) = &ctx.forge_client {
        let existing_fut = async {
            if ctx.is_unreleased_head() {
                Ok(None)
            } else {
                gh.get_release_by_tag(&ctx.tag).await
            }
        };
        let recent_fut = async {
            if !match_style {
                return vec![];
            }
            match gh.list_recent_releases(3).await {
                Ok(releases) => releases
                    .into_iter()
                    .filter(|r| r.tag_name != ctx.tag)
                    .filter_map(|r| {
                        let body = r.body.unwrap_or_default();
                        if body.is_empty() {
                            None
                        } else {
                            Some((r.tag_name, body))
                        }
                    })
                    .take(2)
                    .collect(),
                Err(e) => {
                    info!("failed to fetch recent releases for style matching: {e}");
                    vec![]
                }
            }
        };
        let (existing_result, recent) = tokio::join!(existing_fut, recent_fut);
        let existing = match existing_result? {
            Some(r) => r.body,
            None => None,
        };
        (existing, recent)
    } else {
        (None, vec![])
    };

    let (existing_release, recent_releases) = if ctx.workflow.preserve_sections {
        let existing = existing_release
            .as_deref()
            .map(crate::workflow::managed_content)
            .transpose()?
            .flatten()
            .map(str::to_owned);
        let recent = recent_releases
            .into_iter()
            .filter_map(|(tag, body)| {
                crate::workflow::managed_content(&body)
                    .ok()
                    .flatten()
                    .map(|content| (tag, content.to_owned()))
            })
            .collect();
        (existing, recent)
    } else {
        (existing_release, recent_releases)
    };

    let emoji = ctx.defaults.emoji.unwrap_or(true);
    let mut system = prompt::system_prompt(
        ctx.repo.kind,
        ctx.system_extra.as_deref(),
        emoji,
        include_release_notes,
        include_changelog,
    );
    if ctx.forge_client.is_none() {
        system = prompt::without_forge_tools(&system);
    }
    let mut user_msg = prompt::user_prompt(&prompt::UserPromptContext {
        tag: &ctx.tag,
        prev_tag: &ctx.prev_tag,
        repo: &ctx.repo,
        git_log: &git_log,
        pr_numbers: &pr_numbers,
        change_requests: &change_requests,
        is_unreleased_head: ctx.is_unreleased_head(),
        changelog_entry: changelog_entry.as_deref(),
        existing_release: existing_release.as_deref(),
        context: ctx.context.as_deref(),
        recent_releases: &recent_releases,
        forge_tools: ctx.forge_client.is_some(),
    });

    if let Some(section) = prompt::commit_credits_section(&commit_credits) {
        user_msg.push_str(&section);
    }

    user_msg.push_str(&format!("\n\nEditorial rules and scope:\n{rule_context}\nOnly describe changes from the supplied git log. Paths in scope: {:?}. Other repository files are context only. Explicit exclusions must not appear in release notes. Include-label overrides take priority over exclusions and the default internal-change filter.\n", ctx.workflow.paths));
    if ctx.workflow.preserve_sections {
        user_msg.push_str("\nReturn only the managed release-note content in release_body. Do not include communique section markers or reproduce hand-written introductions, installation instructions, or footers outside the managed section. When no managed section exists, generate fresh notes from the supplied changes.\n");
    }
    if ctx.workflow.review_report.is_some() || ctx.workflow.draft.is_some() {
        user_msg.push_str("Return coverage for EVERY commit in the supplied log, using its exact commit ID, status included/omitted/uncertain, and a specific reason. Do not claim a change is included unless it appears in the final notes.\n");
    }
    if ctx.workflow.migration_guide.is_some() {
        user_msg.push_str("Return migration_guide as a standalone Markdown upgrade guide. For each verified breaking change explain who is affected, required steps, and sourced before/after examples. If no migration is needed, say so explicitly. Flag unknown details instead of inventing steps.\n");
    }
    job.prop("message", "Generating release notes...");
    let tool_defs = tools::all_definitions(
        ctx.forge_client.as_ref().map(ForgeClient::kind),
        include_release_notes,
        include_changelog,
    );

    let verify_links = !dry_run && ctx.defaults.verify_links.unwrap_or(true);
    // Links to the release's own pull requests need no request to confirm. On
    // GitHub the `(#123)` suffix comes from the merge itself. On GitLab a
    // `!123` in a commit message is free text that may name a merge request
    // that doesn't exist, so only numbers the API reported count.
    let mut known_links: Vec<String> =
        known_change_requests(ctx.repo.kind, &pr_numbers, &confirmed_refs)
            .map(|n| ctx.repo.change_request_url(n))
            .collect();
    // The notes can be written before the tag is pushed. The links to the new
    // release, one of which the prompt asks for, only work after that.
    if !ctx.is_unreleased_head() {
        known_links.extend(ctx.repo.release_links(&ctx.prev_tag, &ctx.tag));
    }

    let mut result = Err(crate::error::Error::Llm("no way to reach the model".into()));
    for (i, source) in ctx.sources.iter().enumerate() {
        let next = ctx.sources.get(i + 1).map(Source::billing);
        let built;
        let client = match source {
            Source::Subscription(_) => None,
            Source::Api(client) => Some(&**client),
            Source::ApiFallback(settings) => {
                built = settings.build().await?;
                Some(&*built)
            }
        };
        result = match (source, client) {
            (Source::Subscription(program), _) => {
                program
                    .run(ClaudeContext {
                        system: &system,
                        user_message: &user_msg,
                        tool_defs: tool_defs.clone(),
                        repo_root: &ctx.repo_root,
                        forge: ctx.forge_client.as_ref(),
                        verify_links,
                        known_links: &known_links,
                        require_release_notes: include_release_notes,
                        require_changelog: include_changelog,
                        stop_at_extra_usage: next.is_some(),
                        job,
                    })
                    .await
            }
            (_, Some(client)) => {
                agent::run(agent::AgentContext {
                    client,
                    system: &system,
                    user_message: &user_msg,
                    tool_defs: tool_defs.clone(),
                    repo_root: &ctx.repo_root,
                    forge: ctx.forge_client.as_ref(),
                    verify_links,
                    known_links: &known_links,
                    require_release_notes: include_release_notes,
                    require_changelog: include_changelog,
                    job,
                })
                .await
            }
            (_, None) => unreachable!("only a subscription has no client"),
        };
        match (&result, next) {
            (Err(crate::error::Error::LimitReached(reason)), Some(next)) => {
                log::warn!(
                    "{} limit reached ({reason}); starting over with the {}",
                    source.billing().description(),
                    next.description()
                );
                job.prop("message", "Generating release notes...");
            }
            (Ok(_), _) if ctx.sources.len() > 1 || client.is_none() => {
                eprintln!("Generated with the {}", source.billing().description());
                break;
            }
            _ => break,
        }
    }
    let mut parsed = result.into_diagnostic()?;
    parsed.review.reconcile(&git_log, excluded);
    Ok(parsed)
}

async fn publish(
    opts: &GenerateOptions,
    ctx: &Context,
    parsed: &ParsedOutput,
    job: &Arc<ProgressJob>,
) -> jdx_err::Result<()> {
    if !opts.publishes_release() || opts.dry_run {
        return Ok(());
    }
    let forge_name = ctx.repo.kind.name();
    job.prop(
        "message",
        &format!("Updating {forge_name} release for {}...", ctx.tag),
    );
    let client = ctx.forge_client.as_ref().unwrap();
    if client.kind() == ForgeKind::GitLab {
        // The release attaches to the tag on GitLab, so make sure it is the
        // commit these notes describe (the tag may be missing or moved there).
        let remote_commit = client.tag_commit(&ctx.tag).await?;
        if remote_commit != ctx.target_commit {
            return Err(jdx_err::err!(
                "Tag {} on GitLab points to {remote_commit}, but these notes were generated for {}. Push the tag or regenerate before publishing.",
                ctx.tag,
                ctx.target_commit
            ));
        }
    }
    let title = if opts.workflow.preserve_sections {
        None
    } else {
        Some(parsed.release_title.as_str())
    };
    match client.get_release_by_tag(&ctx.tag).await? {
        Some(release) => {
            let body = if opts.workflow.preserve_sections {
                crate::workflow::merge_body(
                    release.body.as_deref().unwrap_or_default(),
                    &parsed.release_body,
                )?
            } else {
                parsed.release_body.clone()
            };
            client.update_release(&release, title, Some(&body)).await?;
        }
        None if client.kind() == ForgeKind::GitLab => {
            // GitLab tags usually have no release yet, so create one.
            let body = if opts.workflow.preserve_sections {
                crate::workflow::merge_body("", &parsed.release_body)?
            } else {
                parsed.release_body.clone()
            };
            client.create_release(&ctx.tag, title, &body).await?;
        }
        None => {
            job.set_status(ProgressStatus::Warn);
            job.prop(
                "message",
                &format!(
                    "No {forge_name} release found for {} — skipping update",
                    ctx.tag
                ),
            );
        }
    }

    Ok(())
}

/// Split changelog content into (head, tail) keeping at most `max_versions` versioned sections
/// in the head. This limits tokens sent to the LLM for large changelogs.
#[cfg(test)]
fn split_changelog(content: &str, max_versions: usize) -> (&str, &str) {
    let mut version_count = 0;

    for (start, line) in lines_outside_code(content) {
        if !is_version_header(line) {
            continue;
        }

        version_count += 1;
        if version_count > max_versions {
            return (&content[..start], &content[start..]);
        }
    }

    (content, "")
}

/// Returns today's date as YYYY-MM-DD using std only.
pub fn today() -> String {
    // Use UNIX_EPOCH + SystemTime to get days, then Hinnant civil_from_days
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let days = (secs / 86400) as i64;

    // Hinnant's civil_from_days (epoch = 1970-01-01 = day 0)
    let z = days + 719468;
    let era = (if z >= 0 { z } else { z - 146096 }) / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };

    format!("{y:04}-{m:02}-{d:02}")
}

#[derive(Debug, Clone, Copy)]
struct ChangelogSection {
    body_start: usize,
    body_end: usize,
}

fn is_unreleased_header(line: &str) -> bool {
    let line = line.trim();
    line == "## Unreleased" || line == "## [Unreleased]" || line.starts_with("## [Unreleased](")
}

fn is_forbidden_unreleased_target_header(line: &str) -> bool {
    let line = line.trim();
    line == "## Unreleased"
        || line == "## [Unreleased]"
        || line.starts_with("## [Unreleased](")
        || line == "## HEAD"
        || line == "## [HEAD]"
        || line.starts_with("## [HEAD](")
}

fn is_version_header(line: &str) -> bool {
    header_version(line).is_some()
}

fn header_version(line: &str) -> Option<&str> {
    let rest = line.trim().strip_prefix("## ")?;
    let rest = rest.trim_start();

    if let Some(bracketed) = rest.strip_prefix('[') {
        let (version, _) = bracketed.split_once(']')?;
        return is_version_like(version).then_some(version);
    }

    let version = rest
        .split_once(char::is_whitespace)
        .map_or(rest, |(version, _)| version);
    is_version_like(version).then_some(version)
}

fn is_version_like(value: &str) -> bool {
    let value = value.strip_prefix('v').unwrap_or(value);
    value.chars().next().is_some_and(|c| c.is_ascii_digit()) && value.contains('.')
}

/// The lines that can be headings, each with its place. What stands in a code block, such
/// as the old changelog in an example, isn't one.
fn lines_outside_code(contents: &str) -> Vec<(usize, &str)> {
    let lines: Vec<&str> = contents.split_inclusive('\n').collect();
    let mut outside = Vec::with_capacity(lines.len());
    // Where the text of the list items starts that the line is in.
    let mut items: Vec<usize> = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while let Some(line) = lines.get(i) {
        let mut length = 1;
        let mut text = line.trim();
        if !text.is_empty() {
            let mut column = indent(line);
            items.retain(|item| *item <= column);
            let base = |items: &[usize]| items.last().copied().unwrap_or_default();
            // More than that makes it a code block without a fence.
            let mut is_text = column - base(&items) < 4;
            while is_text && let Some(width) = list_marker(text) {
                column += width;
                items.push(column);
                text = &text[width..];
            }
            if is_text && let Some(found) = fenced_lines(text, &lines[i + 1..], base(&items)) {
                length += found;
                is_text = false;
            }
            if is_text {
                outside.push((start, *line));
            }
        }
        start += lines[i..i + length].iter().map(|l| l.len()).sum::<usize>();
        i += length;
    }
    outside
}

/// The column where the text of a line starts.
fn indent(line: &str) -> usize {
    let spaces = line.chars().take_while(|c| matches!(c, ' ' | '\t'));
    spaces.fold(0, |column, c| match c {
        '\t' => column / 4 * 4 + 4,
        _ => column + 1,
    })
}

/// How wide the marker of a list item is, with the spaces after it.
fn list_marker(text: &str) -> Option<usize> {
    let rest = match text.strip_prefix(['-', '*', '+']) {
        Some(rest) => rest,
        None => text
            .trim_start_matches(|c: char| c.is_ascii_digit())
            .strip_prefix(['.', ')'])
            .filter(|_| text.starts_with(|c: char| c.is_ascii_digit()))?,
    };
    let spaces = rest.len() - rest.trim_start_matches(' ').len();
    match spaces {
        0 => None,
        1..=4 => Some(text.len() - rest.len() + spaces),
        _ => Some(text.len() - rest.len() + 1),
    }
}

/// How many of the lines after `first` belong to the code block that it opens, if it opens
/// one. `base` is where the text of its list item starts.
fn fenced_lines(first: &str, rest: &[&str], base: usize) -> Option<usize> {
    let marker = first.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let info = first.trim_start_matches(marker);
    let length = first.len() - info.len();
    if length < 3 || marker == '`' && info.contains('`') {
        return None;
    }
    for (i, line) in rest.iter().enumerate() {
        let text = line.trim();
        if text.is_empty() {
            continue;
        }
        // The end of the list item ends its code block too.
        if indent(line) < base {
            return Some(i);
        }
        let is_marker = text.len() >= length && text.chars().all(|c| c == marker);
        if is_marker && indent(line) - base < 4 {
            return Some(i + 1);
        }
    }
    // One that nobody closed must not hide the rest of the changelog.
    None
}

fn changelog_version(tag: &str) -> &str {
    let version = tag.rsplit('/').next().unwrap_or(tag);
    version.strip_prefix('v').unwrap_or(version)
}

fn find_version_section_start(contents: &str, version: &str) -> Option<usize> {
    let version = changelog_version(version);

    lines_outside_code(contents)
        .into_iter()
        .find(|(_, line)| {
            header_version(line)
                .map(|header| header.strip_prefix('v').unwrap_or(header) == version)
                .unwrap_or(false)
        })
        .map(|(start, _)| start)
}

/// Where the first version of a changelog starts, which is the newest one.
pub fn find_version_header(contents: &str) -> Option<usize> {
    lines_outside_code(contents)
        .into_iter()
        .find(|(_, line)| is_version_header(line))
        .map(|(start, _)| start)
}

fn find_next_version_section_start(contents: &str, after: usize) -> Option<usize> {
    lines_outside_code(contents)
        .into_iter()
        .find(|(start, line)| *start > after && is_version_header(line))
        .map(|(start, _)| start)
}

fn join_changelog_head_tail(head: &str, tail: &str) -> String {
    let head = head.trim_end();
    let tail = tail.trim_start_matches(['\r', '\n']);

    if tail.is_empty() {
        head.to_string()
    } else if head.is_empty() {
        tail.to_string()
    } else {
        format!("{head}\n\n{tail}")
    }
}

fn format_version_header(existing: &str, version: &str, date: &str, release_url: &str) -> String {
    let version = changelog_version(version);
    let template = lines_outside_code(existing)
        .into_iter()
        .find(|(_, line)| is_version_header(line))
        .map(|(_, line)| line.trim());

    let Some(template) = template else {
        return format!("## [{version}]({release_url}) - {date}");
    };

    if template.starts_with("## [") {
        if template.contains("](") {
            if template.contains(" - ") {
                format!("## [{version}]({release_url}) - {date}")
            } else {
                format!("## [{version}]({release_url})")
            }
        } else if template.contains(" - ") {
            format!("## [{version}] - {date}")
        } else {
            format!("## [{version}]")
        }
    } else {
        let prefix = if template.trim_start_matches("## ").starts_with('v') {
            "v"
        } else {
            ""
        };
        if template.contains(" - ") {
            format!("## {prefix}{version} - {date}")
        } else {
            format!("## {prefix}{version}")
        }
    }
}

fn remove_version_section(contents: &str, version: &str) -> String {
    let Some(start) = find_version_section_start(contents, version) else {
        return contents.to_string();
    };
    let end = find_next_version_section_start(contents, start).unwrap_or(contents.len());
    join_changelog_head_tail(&contents[..start], &contents[end..])
}

fn upsert_version_changelog(
    existing: &str,
    tag: &str,
    date: &str,
    release_url: &str,
    changelog: &str,
) -> jdx_err::Result<String> {
    let existing = repair_changelog_section_boundaries(existing);
    let version = changelog_version(tag);
    let header = format_version_header(&existing, version, date, release_url);
    let body = changelog.trim();
    let section = if body.is_empty() {
        header
    } else {
        format!("{header}\n\n{body}")
    };

    let without_existing = remove_version_section(&existing, version);
    let Some(unreleased) = find_unreleased_section(&without_existing)? else {
        return Err(jdx_err::err!(
            "CHANGELOG.md exists but does not contain ## [Unreleased] or ## Unreleased; add an Unreleased section before running `communique generate {} --changelog`.",
            tag
        ));
    };

    let before = without_existing[..unreleased.body_end].trim_end();
    let after = without_existing[unreleased.body_end..].trim_start_matches(['\r', '\n']);
    let updated = if after.is_empty() {
        format!("{before}\n\n{section}")
    } else {
        format!("{before}\n\n{section}\n\n{after}")
    };

    Ok(format!("{}\n", updated.trim_end()))
}

fn repair_changelog_section_boundaries(content: &str) -> String {
    let mut repaired = String::with_capacity(content.len());
    let mut rest = content;

    while let Some(pos) = rest.find(")## ") {
        let (before, after_marker) = rest.split_at(pos + 1);
        repaired.push_str(before);
        if is_version_header(after_marker.lines().next().unwrap_or("")) {
            repaired.push_str("\n\n");
        }
        rest = after_marker;
    }

    repaired.push_str(rest);
    repaired
}

#[cfg(test)]
fn read_changelog_entry(repo_root: &Path, tag: &str) -> Option<String> {
    read_changelog_entry_at(&repo_root.join("CHANGELOG.md"), tag)
}
pub fn read_changelog_entry_at(path: &Path, tag: &str) -> Option<String> {
    changelog_entry(&xx::file::read_to_string(path).ok()?, tag).map(String::from)
}

/// The section of a version, with its heading.
pub fn changelog_entry<'a>(contents: &'a str, tag: &str) -> Option<&'a str> {
    let start = find_version_section_start(contents, tag)?;
    let end = find_next_version_section_start(contents, start).unwrap_or(contents.len());

    Some(contents[start..end].trim())
}

fn find_unreleased_section(contents: &str) -> jdx_err::Result<Option<ChangelogSection>> {
    let lines = lines_outside_code(contents);
    let mut unreleased_index = None;
    for (index, (_, line)) in lines.iter().enumerate() {
        if is_unreleased_header(line) && unreleased_index.replace(index).is_some() {
            return Err(jdx_err::err!(
                "CHANGELOG.md contains multiple Unreleased sections; cannot update safely."
            ));
        }
    }

    let Some(index) = unreleased_index else {
        return Ok(None);
    };

    let body_start = lines[index].0 + lines[index].1.len();
    let mut body_end = contents.len();
    for (start, line) in lines.iter().skip(index + 1) {
        if is_version_header(line) {
            body_end = *start;
            break;
        }
    }

    Ok(Some(ChangelogSection {
        body_start,
        body_end,
    }))
}

fn normalize_generated_changelog_body(generated: &str) -> String {
    generated
        .lines()
        .filter(|line| !is_forbidden_unreleased_target_header(line))
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

fn new_unreleased_changelog(generated: &str) -> String {
    let body = normalize_generated_changelog_body(generated);
    if body.is_empty() {
        "# Changelog\n\n## [Unreleased]\n".to_string()
    } else {
        format!("# Changelog\n\n## [Unreleased]\n\n{body}\n")
    }
}

fn replace_unreleased_section(existing: &str, generated: &str) -> jdx_err::Result<String> {
    let Some(section) = find_unreleased_section(existing)? else {
        return Err(jdx_err::err!(
            "CHANGELOG.md exists but does not contain ## [Unreleased] or ## Unreleased; add an Unreleased section before running `communique generate HEAD --changelog`."
        ));
    };

    let body = normalize_generated_changelog_body(generated);
    let mut updated = existing[..section.body_start].trim_end().to_string();

    if !body.is_empty() {
        updated.push_str("\n\n");
        updated.push_str(&body);
    }

    let tail = existing[section.body_end..].trim_start_matches(['\r', '\n']);
    if !tail.is_empty() {
        updated.push_str("\n\n");
        updated.push_str(tail);
    }

    Ok(format!("{}\n", updated.trim_end()))
}

#[cfg(test)]
fn read_unreleased_section(repo_root: &Path) -> jdx_err::Result<Option<String>> {
    read_unreleased_section_at(&repo_root.join("CHANGELOG.md"))
}
fn read_unreleased_section_at(path: &Path) -> jdx_err::Result<Option<String>> {
    let contents = match std::fs::read_to_string(path) {
        Ok(contents) => contents,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(crate::error::Error::Io(err).into()),
    };

    let Some(section) = find_unreleased_section(&contents)? else {
        return Ok(None);
    };

    Ok(Some(
        contents[section.body_start..section.body_end]
            .trim()
            .to_string(),
    ))
}

async fn update_changelog(
    ctx: &Context,
    parsed: &ParsedOutput,
    dry_run: bool,
    job: &Arc<ProgressJob>,
) -> jdx_err::Result<()> {
    job.prop("message", "Updating CHANGELOG.md...");

    let changelog_path = ctx.repo_root.join(
        ctx.workflow
            .changelog_path
            .as_deref()
            .unwrap_or(Path::new("CHANGELOG.md")),
    );
    if ctx.is_unreleased_head() {
        debug_assert_eq!(ctx.tag, "HEAD");
        let updated = match std::fs::read_to_string(&changelog_path) {
            Ok(existing) => replace_unreleased_section(&existing, &parsed.changelog)?,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                new_unreleased_changelog(&parsed.changelog)
            }
            Err(err) => return Err(crate::error::Error::Io(err).into()),
        };

        if !dry_run {
            xx::file::write(&changelog_path, updated)?;
            info!("wrote {}", changelog_path.display());
        }

        return Ok(());
    }

    let existing = xx::file::read_to_string(&changelog_path)
        .unwrap_or_else(|_| "# Changelog\n\n## [Unreleased]\n".to_string());

    let date = today();
    let release_url = ctx.repo.release_url(&ctx.tag);

    let content =
        upsert_version_changelog(&existing, &ctx.tag, &date, &release_url, &parsed.changelog)?;
    if !dry_run {
        xx::file::write(&changelog_path, content)?;
        info!("wrote {}", changelog_path.display());
    }

    Ok(())
}

/// Maximum number of commits whose merge requests are looked up through the
/// GitLab API when their messages don't reference one.
const MAX_MERGE_REQUEST_LOOKUPS: usize = 100;

/// Map each commit's short hash to the pull/merge requests it belongs to.
///
/// On GitLab, also return the merge request numbers the API reported. The
/// numbers taken from commit messages are only text a commit author wrote.
async fn change_refs(
    ctx: &Context,
    log: &str,
) -> jdx_err::Result<(std::collections::HashMap<String, Vec<u64>>, Vec<u64>)> {
    if ctx.repo.kind == ForgeKind::GitHub {
        let map = log
            .lines()
            .filter_map(|line| {
                let sha = line.split_whitespace().next()?;
                Some((sha.to_string(), git::extract_pr_numbers(line)))
            })
            .collect();
        return Ok((map, Vec::new()));
    }
    let refs = git::merge_request_refs(
        &ctx.repo_root,
        &ctx.prev_tag,
        &ctx.target_commit,
        &ctx.workflow.paths,
        &ctx.repo.path,
    )?;
    // Key the map by the abbreviations `log` uses. Joining on the full hash
    // keeps commits matched even if git picks a different abbreviation length
    // between the two reads.
    let refs: Vec<_> = refs
        .into_iter()
        .map(|(short, full, numbers)| {
            let key = log
                .lines()
                .filter_map(|line| line.split_whitespace().next())
                .find(|sha| full.starts_with(sha))
                .map_or(short, str::to_string);
            (key, full, numbers)
        })
        .collect();
    let mut map: std::collections::HashMap<String, Vec<u64>> = refs
        .iter()
        .map(|(short, _, numbers)| (short.clone(), numbers.clone()))
        .collect();
    let mut confirmed = Vec::new();
    let Some(ForgeClient::GitLab(gitlab)) = &ctx.forge_client else {
        return Ok((map, confirmed));
    };
    // Squash and fast-forward merges leave no `!123` in the commit message,
    // so ask GitLab which merged merge request introduced each commit.
    let unresolved: Vec<_> = refs
        .iter()
        .filter(|(_, _, numbers)| numbers.is_empty())
        .collect();
    if unresolved.len() > MAX_MERGE_REQUEST_LOOKUPS {
        info!(
            "looking up merge requests for the first {MAX_MERGE_REQUEST_LOOKUPS} of {} commits without a merge request reference",
            unresolved.len()
        );
    }
    let unresolved: Vec<_> = unresolved
        .into_iter()
        .take(MAX_MERGE_REQUEST_LOOKUPS)
        .collect();
    for chunk in unresolved.chunks(8) {
        let results = futures_util::future::join_all(
            chunk
                .iter()
                .map(|(_, full, _)| gitlab.merged_requests_for_commit(full)),
        )
        .await;
        for ((short, _, _), result) in chunk.iter().zip(results) {
            match result {
                Ok(numbers) => {
                    confirmed.extend(numbers.iter().copied());
                    map.insert(short.clone(), numbers);
                }
                // Without labels, a commit whose lookup failed would look
                // like one with no merge request and slip past label rules.
                Err(e) if rules_active(&ctx.rules) => {
                    return Err(jdx_err::err!(
                        "failed to look up the merge request for {short}, which label rules need: {e}"
                    ));
                }
                Err(e) => info!("failed to look up merge requests for {short}: {e}"),
            }
        }
    }
    Ok((map, confirmed))
}

/// The release's pull/merge requests whose links need no check.
fn known_change_requests<'a>(
    kind: ForgeKind,
    numbers: &'a [u64],
    confirmed: &'a [u64],
) -> impl Iterator<Item = u64> + 'a {
    numbers
        .iter()
        .copied()
        .filter(move |n| kind == ForgeKind::GitHub || confirmed.contains(n))
}

/// Most pull/merge requests whose descriptions are fetched before the first
/// turn. The model fetches any others itself with `get_pr`.
const MAX_PREFETCHED_CHANGE_REQUESTS: usize = 150;

/// Longest time spent fetching descriptions before the first turn. Forge
/// requests retry with backoff for minutes, so during an outage the prefetch
/// stops here and the model fetches the rest with `get_pr`.
const PREFETCH_TIME_LIMIT: std::time::Duration = std::time::Duration::from_secs(60);

/// Fetch the pull/merge requests the release's commits name, so their
/// descriptions go into the first prompt and the model does not need a tool
/// call for each. `fetched` holds any that label rules already loaded. One
/// that cannot be fetched within `time_limit` is left for the model to request.
async fn prefetch_change_requests(
    forge: &ForgeClient,
    numbers: &[u64],
    mut fetched: std::collections::BTreeMap<u64, forge::ChangeRequest>,
    time_limit: std::time::Duration,
) -> Vec<forge::ChangeRequest> {
    let deadline = tokio::time::Instant::now() + time_limit;
    let mut wanted: Vec<u64> = Vec::new();
    for number in numbers {
        if !wanted.contains(number) && wanted.len() < MAX_PREFETCHED_CHANGE_REQUESTS {
            wanted.push(*number);
        }
    }
    let missing: Vec<u64> = wanted
        .iter()
        .copied()
        .filter(|n| !fetched.contains_key(n))
        .collect();
    let mut timed_out = 0;
    for chunk in missing.chunks(8) {
        if tokio::time::Instant::now() >= deadline {
            timed_out += chunk.len();
            continue;
        }
        let results = futures_util::future::join_all(
            chunk
                .iter()
                .map(|n| tokio::time::timeout_at(deadline, forge.get_change_request(*n))),
        )
        .await;
        for (number, result) in chunk.iter().zip(results) {
            match result {
                Ok(Ok(pr)) => {
                    fetched.insert(*number, pr);
                }
                Ok(Err(e)) => info!(
                    "failed to fetch {} ahead of time: {e}",
                    forge.kind().change_ref(*number)
                ),
                Err(_) => timed_out += 1,
            }
        }
    }
    if timed_out > 0 {
        info!(
            "stopped fetching descriptions after {}s; {timed_out} are left for the model to fetch",
            time_limit.as_secs()
        );
    }
    wanted.iter().filter_map(|n| fetched.remove(n)).collect()
}

fn rules_active(rules: &crate::workflow::Rules) -> bool {
    !rules.include_labels.is_empty()
        || !rules.exclude_labels.is_empty()
        || !rules.categories.is_empty()
}

async fn apply_rules(
    ctx: &Context,
    log: &str,
    change_refs: &std::collections::HashMap<String, Vec<u64>>,
    prs: &mut std::collections::BTreeMap<u64, forge::ChangeRequest>,
) -> jdx_err::Result<(String, Vec<crate::workflow::Coverage>, String)> {
    let rules = &ctx.rules;
    if !rules_active(rules) {
        return Ok((log.into(), vec![], String::new()));
    }
    let gh = ctx.forge_client.as_ref().ok_or_else(|| {
        jdx_err::err!(
            "{} is required to apply configured label rules",
            ctx.repo.kind.token_var()
        )
    })?;
    let line_refs = |line: &str| -> Vec<u64> {
        let sha = line.split_whitespace().next().unwrap_or_default();
        change_refs.get(sha).cloned().unwrap_or_default()
    };
    for number in log.lines().flat_map(line_refs) {
        if let std::collections::btree_map::Entry::Vacant(entry) = prs.entry(number) {
            entry.insert(gh.get_change_request(number).await?);
        }
    }
    let mut kept = Vec::new();
    let mut excluded = Vec::new();
    let mut guidance = String::new();
    for line in log.lines() {
        let numbers = line_refs(line);
        let labels: Vec<_> = numbers
            .iter()
            .filter_map(|n| prs.get(n))
            .flat_map(|pr| pr.labels.iter().map(String::as_str))
            .collect();
        let include = rules
            .include_labels
            .iter()
            .any(|l| labels.contains(&l.as_str()));
        let skip = rules
            .exclude_labels
            .iter()
            .find(|l| labels.contains(&l.as_str()));
        let sha = line.split_whitespace().next().unwrap_or_default();
        if !include && let Some(label) = skip {
            excluded.push(crate::workflow::Coverage {
                commit: sha.into(),
                status: "omitted".into(),
                reason: format!("Excluded by configured PR label '{label}'."),
            });
            guidance.push_str(&format!(
                "Do not include commit {sha}: excluded by label {label}.\n"
            ));
            continue;
        }
        kept.push(line);
        if include {
            guidance.push_str(&format!(
                "Commit {sha} MUST appear in the notes (include-label override).\n"
            ));
        }
        for (label, category) in &rules.categories {
            if labels.contains(&label.as_str()) {
                guidance.push_str(&format!(
                    "Categorize commit {sha} under {category} (label {label}).\n"
                ));
            }
        }
    }
    Ok((kept.join("\n"), excluded, guidance))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::Usage;
    use crate::llm::{StopReason, ToolCall, TurnResponse};
    use crate::test_helpers::{
        MockLlmClient, TempRepo, fake_usage, fake_usage_with, submit_tool_call,
    };
    use serde_json::json;
    use wiremock::matchers::{header, method, path, path_regex};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn gh_client(token: &str, uri: &str) -> ForgeClient {
        ForgeClient::GitHub(
            crate::github::GitHubClient::with_base_url(token.into(), "test/repo", uri.into())
                .unwrap(),
        )
    }

    fn test_opts(tag: &str) -> GenerateOptions {
        GenerateOptions {
            tag: tag.into(),
            workflow: Default::default(),
            prev_tag: None,
            github_release: false,
            gitlab_release: false,
            changelog: false,
            concise: false,
            dry_run: false,
            repo: None,
            model: None,
            max_tokens: None,
            claude: None,
            provider: None,
            base_url: None,
            headers: vec![],
            openai_api: None,
            openai_reasoning: None,
            output: None,
            config: None,
        }
    }

    fn test_context(repo_root: PathBuf, tag: &str, prev_tag: &str) -> Context {
        Context {
            repo_root,
            repo: forge::Repo::github("test/repo"),
            tag: tag.into(),
            target_commit: tag.into(),
            prev_tag: prev_tag.into(),
            sources: vec![Source::Api(Box::new(MockLlmClient::new(vec![])))],
            workflow: Default::default(),
            rules: Default::default(),
            defaults: Defaults::default(),
            system_extra: None,
            context: None,
            forge_client: None,
        }
    }

    fn test_parsed_output(changelog: &str) -> ParsedOutput {
        ParsedOutput {
            changelog: changelog.into(),
            release_title: "Title".into(),
            release_body: "Body".into(),
            review: crate::workflow::Review::default(),
            usage: Usage::default(),
        }
    }

    #[tokio::test]
    async fn direct_publish_preserves_manual_text_and_refuses_invalid_markers() {
        use crate::workflow::{END, START};
        for malformed in [false, true] {
            let server = MockServer::start().await;
            let body = if malformed {
                START.to_owned()
            } else {
                format!("Manual intro\n{START}\nOld\n{END}\nManual footer")
            };
            Mock::given(method("GET"))
                .and(path("/repos/test/repo/releases/tags/v2"))
                .respond_with(ResponseTemplate::new(200).set_body_json(
                    json!({"id": 7, "tag_name": "v2", "name": "Manual title", "body": body}),
                ))
                .mount(&server)
                .await;
            Mock::given(method("PATCH")).and(path("/repos/test/repo/releases/7"))
                .and(wiremock::matchers::body_json(json!({"tag_name": "v2", "body": format!("Manual intro\n{START}\nBody\n{END}\nManual footer")})))
                .respond_with(ResponseTemplate::new(200)).expect(if malformed { 0 } else { 1 }).mount(&server).await;
            let repo = TempRepo::new();
            let mut ctx = test_context(repo.path().to_path_buf(), "v2", "v1");
            ctx.forge_client = Some(gh_client("token", &server.uri()));
            let mut opts = test_opts("v2");
            opts.github_release = true;
            opts.workflow.preserve_sections = true;
            let job = Arc::new(ProgressJobBuilder::new().build());
            assert_eq!(
                publish(&opts, &ctx, &test_parsed_output("Change"), &job)
                    .await
                    .is_err(),
                malformed
            );
            server.verify().await;
        }
    }

    #[tokio::test]
    async fn preserve_sections_prompt_contains_only_managed_content() {
        use crate::workflow::{END, START};
        for body in [
            format!("PRIVATE INTRO\n{START}\nExisting managed text\n{END}\nPRIVATE FOOTER"),
            "PRIVATE UNMARKED BODY".into(),
            format!("{START} invalid"),
        ] {
            let server = MockServer::start().await;
            Mock::given(method("GET"))
                .and(path("/repos/test/repo/releases/tags/v2.0.0"))
                .respond_with(
                    ResponseTemplate::new(200)
                        .set_body_json(json!({"id": 1, "tag_name": "v2.0.0", "body": body})),
                )
                .mount(&server)
                .await;
            Mock::given(method("GET")).and(path("/repos/test/repo/releases"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!([
                    {"id": 2, "tag_name": "v1.0.0", "body": format!("PRIVATE STYLE INTRO\n{START}\nManaged style example\n{END}\nPRIVATE STYLE FOOTER")},
                    {"id": 3, "tag_name": "v0.9.0", "body": "PRIVATE UNMARKED STYLE"}
                ]))).mount(&server).await;
            let repo = TempRepo::new();
            repo.write_file("file", "old");
            repo.commit("Initial");
            repo.tag("v1.0.0");
            repo.write_file("file", "new");
            repo.commit("Feature");
            repo.tag("v2.0.0");
            let client = MockLlmClient::new(vec![TurnResponse {
                tool_calls: vec![submit_tool_call("Change", "Title", "Notes")],
                text: None,
                stop_reason: StopReason::ToolUse,
                usage: fake_usage(),
            }]);
            let prompts = client.prompts.clone();
            let mut ctx = test_context(repo.path().to_path_buf(), "v2.0.0", "v1.0.0");
            ctx.sources = vec![Source::Api(Box::new(client))];
            ctx.workflow.preserve_sections = true;
            ctx.forge_client = Some(gh_client("token", &server.uri()));
            let job = Arc::new(ProgressJobBuilder::new().build());
            let result = generate_notes(&ctx, true, true, true, &job).await;
            let prompts = prompts.lock().unwrap();
            if body.ends_with("invalid") {
                assert!(result.is_err());
                assert!(
                    prompts.is_empty(),
                    "invalid markers must fail before a model call"
                );
            } else {
                result.unwrap();
                let prompt = &prompts[0];
                assert!(!prompt.contains("PRIVATE"));
                assert!(!prompt.contains(START));
                assert!(!prompt.contains(END));
                assert!(prompt.contains("Managed style example"));
                assert!(prompt.contains("Return only the managed release-note content"));
                assert_eq!(
                    prompt.contains("Existing managed text"),
                    body.contains(START)
                );
            }
        }
    }

    #[tokio::test]
    async fn generation_uses_the_pinned_target_after_head_moves() {
        let repo = TempRepo::new();
        repo.write_file("file", "old");
        repo.commit("Initial");
        repo.tag("v1.0.0");
        repo.write_file("file", "reviewed");
        repo.commit("Reviewed feature");
        let target = git::verify_ref(repo.path(), "HEAD").unwrap();
        repo.write_file("file", "later");
        repo.commit("Later unrelated feature");
        let mut ctx = test_context(repo.path().to_path_buf(), "HEAD", "v1.0.0");
        ctx.target_commit = target;
        let client = MockLlmClient::new(vec![TurnResponse {
            tool_calls: vec![submit_tool_call("Change", "Title", "Notes")],
            text: None,
            stop_reason: StopReason::ToolUse,
            usage: fake_usage(),
        }]);
        let prompts = client.prompts.clone();
        ctx.sources = vec![Source::Api(Box::new(client))];
        let job = Arc::new(ProgressJobBuilder::new().build());
        generate_notes(&ctx, true, true, true, &job).await.unwrap();
        let prompt = &prompts.lock().unwrap()[0];
        assert!(prompt.contains("Reviewed feature"));
        assert!(!prompt.contains("Later unrelated feature"));
    }

    #[tokio::test]
    async fn gitlab_lookup_failures_stop_generation_only_when_labels_matter() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path_regex(
                r"^/api/v4/projects/group%2Fproj/repository/commits/[0-9a-f]{40}/merge_requests$",
            ))
            .respond_with(ResponseTemplate::new(403))
            .mount(&server)
            .await;
        let repo = TempRepo::new();
        repo.write_file("f", "a");
        repo.commit("base");
        repo.tag("v1");
        repo.write_file("f", "b");
        repo.commit("fix: squashed change");
        let mut ctx = test_context(repo.path().to_path_buf(), "HEAD", "v1");
        ctx.repo = forge::Repo::gitlab("group/proj", &server.uri());
        ctx.forge_client = Some(ForgeClient::GitLab(
            crate::gitlab::GitLabClient::new(
                "token".into(),
                "group/proj",
                &format!("{}/api/v4", server.uri()),
            )
            .unwrap(),
        ));
        let (refs, confirmed) = change_refs(&ctx, "").await.unwrap();
        assert!(refs.values().all(Vec::is_empty));
        assert!(confirmed.is_empty());
        ctx.rules.exclude_labels = vec!["skip".into()];
        let err = change_refs(&ctx, "").await.unwrap_err();
        assert!(err.to_string().contains("label rules"), "{err}");
    }

    /// A release with two pull requests and a model that submits at once.
    fn prefetch_fixture() -> (TempRepo, Context, Arc<std::sync::Mutex<Vec<String>>>) {
        let repo = TempRepo::new();
        repo.write_file("a", "1");
        repo.commit("initial");
        repo.tag("v1");
        repo.write_file("a", "2");
        repo.commit("feat: add feature (#1)");
        repo.write_file("a", "3");
        repo.commit("fix: repair thing (#2)");
        repo.tag("v2");
        let client = MockLlmClient::new(vec![TurnResponse {
            tool_calls: vec![submit_tool_call("### Added\n- Feature", "v2", "Notes")],
            text: None,
            stop_reason: StopReason::ToolUse,
            usage: fake_usage(),
        }]);
        let prompts = client.prompts.clone();
        let mut ctx = test_context(repo.path().to_path_buf(), "v2", "v1");
        ctx.sources = vec![Source::Api(Box::new(client))];
        ctx.defaults.verify_links = Some(false);
        (repo, ctx, prompts)
    }

    /// A GitHub API with no releases, for tests that only read pull requests.
    async fn server_without_releases() -> MockServer {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/repos/test/repo/releases"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
            .mount(&server)
            .await;
        server
    }

    async fn mount_pull(server: &MockServer, number: u64, body: &str, calls: u64) {
        Mock::given(method("GET"))
            .and(path(format!("/repos/test/repo/pulls/{number}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "number": number, "title": format!("Change {number}"), "body": body,
                "user": {"login": "dev"}, "labels": [{"name": "enhancement"}]
            })))
            .expect(calls)
            .mount(server)
            .await;
    }

    #[tokio::test]
    async fn pull_request_descriptions_are_in_the_first_prompt() {
        let server = server_without_releases().await;
        mount_pull(&server, 1, "Adds the `--fast` flag.", 1).await;
        // #2 is not served: a failed fetch is left for the model to request.
        let (_repo, mut ctx, prompts) = prefetch_fixture();
        ctx.forge_client = Some(gh_client("token", &server.uri()));

        let job = Arc::new(ProgressJobBuilder::new().build());
        generate_notes(&ctx, false, true, true, &job).await.unwrap();

        let prompt = &prompts.lock().unwrap()[0];
        assert!(
            prompt.contains(
                "<pull_request number=\"1\">\nPR #1: Change 1\nAuthor: @dev\nLabels: enhancement\n\nAdds the `--fast` flag.\n</pull_request>"
            ),
            "{prompt}"
        );
        assert!(prompt.contains("Not included (use `get_pr` for these): #2"));
        assert!(!prompt.contains("to understand these changes in detail"));
    }

    #[tokio::test]
    async fn label_rules_and_the_prompt_share_one_fetch_per_pull_request() {
        let server = server_without_releases().await;
        mount_pull(&server, 1, "First.", 1).await;
        mount_pull(&server, 2, "Second.", 1).await;
        let (_repo, mut ctx, prompts) = prefetch_fixture();
        ctx.forge_client = Some(gh_client("token", &server.uri()));
        ctx.rules.exclude_labels = vec!["internal".into()];

        let job = Arc::new(ProgressJobBuilder::new().build());
        generate_notes(&ctx, false, true, true, &job).await.unwrap();

        let prompt = &prompts.lock().unwrap()[0];
        assert!(prompt.contains("First.") && prompt.contains("Second."));
        assert!(!prompt.contains("Not included"));
    }

    #[tokio::test]
    async fn prefetch_prs_false_leaves_descriptions_to_the_model() {
        let server = server_without_releases().await;
        mount_pull(&server, 1, "First.", 0).await;
        mount_pull(&server, 2, "Second.", 0).await;
        let (_repo, mut ctx, prompts) = prefetch_fixture();
        ctx.forge_client = Some(gh_client("token", &server.uri()));
        ctx.defaults.prefetch_prs = Some(false);

        let job = Arc::new(ProgressJobBuilder::new().build());
        generate_notes(&ctx, false, true, true, &job).await.unwrap();

        let prompt = &prompts.lock().unwrap()[0];
        assert!(prompt.contains("Use the `get_pr` and `get_pr_diff` tools"));
        assert!(!prompt.contains("<pull_request"));
    }

    #[tokio::test]
    async fn prefetch_keeps_log_order_and_fetches_each_number_once() {
        let server = MockServer::start().await;
        mount_pull(&server, 5, "Five.", 1).await;
        mount_pull(&server, 3, "Three.", 0).await;
        let forge = gh_client("token", &server.uri());
        let mut loaded = std::collections::BTreeMap::new();
        loaded.insert(
            3,
            forge::ChangeRequest {
                number: 3,
                title: "Loaded by label rules".into(),
                body: None,
                author: "dev".into(),
                labels: vec![],
                closes: vec![],
            },
        );
        let fetched =
            prefetch_change_requests(&forge, &[5, 3, 5, 9], loaded, PREFETCH_TIME_LIMIT).await;
        let numbers: Vec<u64> = fetched.iter().map(|pr| pr.number).collect();
        assert_eq!(numbers, [5, 3]);
    }

    #[tokio::test]
    async fn prefetch_stops_at_its_time_limit() {
        let server = MockServer::start().await;
        mount_pull(&server, 1, "Quick.", 1).await;
        Mock::given(method("GET"))
            .and(path("/repos/test/repo/pulls/2"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({
                        "number": 2, "title": "Slow", "body": "",
                        "user": {"login": "dev"}, "labels": []
                    }))
                    .set_delay(std::time::Duration::from_secs(30)),
            )
            .mount(&server)
            .await;
        let forge = gh_client("token", &server.uri());
        let started = std::time::Instant::now();
        let fetched = prefetch_change_requests(
            &forge,
            &[1, 2],
            std::collections::BTreeMap::new(),
            std::time::Duration::from_millis(500),
        )
        .await;
        assert!(started.elapsed() < std::time::Duration::from_secs(10));
        let numbers: Vec<u64> = fetched.iter().map(|pr| pr.number).collect();
        assert_eq!(numbers, [1]);
    }

    #[tokio::test]
    async fn only_gitlab_merge_requests_the_api_reported_skip_link_checks() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path_regex(
                r"^/api/v4/projects/group%2Fproj/repository/commits/[0-9a-f]{40}/merge_requests$",
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([
                {"iid": 7, "state": "merged"},
                {"iid": 8, "state": "opened"}
            ])))
            .expect(1)
            .mount(&server)
            .await;
        let repo = TempRepo::new();
        repo.write_file("f", "a");
        repo.commit("base");
        repo.tag("v1");
        repo.write_file("f", "b");
        repo.commit("fix: mentions a merge request\n\nSee !9");
        repo.write_file("f", "c");
        repo.commit("fix: squashed change");
        let mut ctx = test_context(repo.path().to_path_buf(), "HEAD", "v1");
        ctx.repo = forge::Repo::gitlab("group/proj", &server.uri());
        ctx.forge_client = Some(ForgeClient::GitLab(
            crate::gitlab::GitLabClient::new(
                "token".into(),
                "group/proj",
                &format!("{}/api/v4", server.uri()),
            )
            .unwrap(),
        ));
        let (refs, confirmed) = change_refs(&ctx, "").await.unwrap();
        let mut numbers: Vec<u64> = refs.values().flatten().copied().collect();
        numbers.sort_unstable();
        assert_eq!(numbers, [7, 9]);
        assert_eq!(confirmed, [7]);
        let known: Vec<u64> =
            known_change_requests(ForgeKind::GitLab, &numbers, &confirmed).collect();
        assert_eq!(known, [7]);
        let known: Vec<u64> = known_change_requests(ForgeKind::GitHub, &numbers, &[]).collect();
        assert_eq!(known, [7, 9]);
    }

    #[tokio::test]
    async fn label_rules_exclude_before_generation_and_include_wins() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/repos/test/repo/pulls/1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "number": 1, "title": "Internal", "body": "", "user": {"login": "test"},
                "labels": [{"name": "skip"}]
            })))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/repos/test/repo/pulls/2"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "number": 2, "title": "Important", "body": "", "user": {"login": "test"},
                "labels": [{"name": "skip"}, {"name": "keep"}, {"name": "bug"}]
            })))
            .expect(1)
            .mount(&server)
            .await;
        let repo = TempRepo::new();
        let mut ctx = test_context(repo.path().to_path_buf(), "v2", "v1");
        ctx.forge_client = Some(gh_client("token", &server.uri()));
        ctx.rules.include_labels = vec!["keep".into()];
        ctx.rules.exclude_labels = vec!["skip".into()];
        ctx.rules.categories.insert("bug".into(), "Fixed".into());
        let log = "abc Internal (#1)\ndef Important (#2)\nghi Followup (#2)";
        let (refs, _) = change_refs(&ctx, log).await.unwrap();
        let (log, excluded, guidance) = apply_rules(&ctx, log, &refs, &mut Default::default())
            .await
            .unwrap();
        assert!(!log.contains("abc"));
        assert!(log.contains("def"));
        assert_eq!(excluded.len(), 1);
        assert!(guidance.contains("def MUST appear"));
        assert!(guidance.contains("under Fixed"));
        ctx.forge_client = None;
        let (refs, _) = change_refs(&ctx, "abc (#1)").await.unwrap();
        assert!(
            apply_rules(&ctx, "abc (#1)", &refs, &mut Default::default())
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn package_changelog_uses_its_own_destination() {
        let repo = TempRepo::new();
        repo.write_file("CHANGELOG.md", "Root changelog");
        repo.write_file("cli/CHANGELOG.md", "# Changelog\n\n## [Unreleased]\n");
        let mut ctx = test_context(repo.path().to_path_buf(), "cli/v2.0.0", "cli/v1.0.0");
        ctx.workflow.changelog_path = Some("cli/CHANGELOG.md".into());
        let job = Arc::new(ProgressJobBuilder::new().build());
        update_changelog(&ctx, &test_parsed_output("- CLI feature"), false, &job)
            .await
            .unwrap();
        update_changelog(
            &ctx,
            &test_parsed_output("- Updated CLI feature"),
            false,
            &job,
        )
        .await
        .unwrap();
        let package_log = std::fs::read_to_string(repo.path().join("cli/CHANGELOG.md")).unwrap();
        assert_eq!(package_log.matches("## [2.0.0]").count(), 1);
        assert!(package_log.contains("- Updated CLI feature"));
        assert_eq!(
            std::fs::read_to_string(repo.path().join("CHANGELOG.md")).unwrap(),
            "Root changelog"
        );
        assert!(
            std::fs::read_to_string(repo.path().join("cli/CHANGELOG.md"))
                .unwrap()
                .contains("CLI feature")
        );
    }

    #[test]
    fn headings_in_code_blocks_dont_count() {
        for (block, is_code) in [
            ("```md\n## 2.0.0\n```", true),
            ("- New:\n\n  ~~~~\n  ```\n  ## 2.0.0\n  ~~~~", true),
            // One that isn't closed doesn't hide what follows.
            ("```md\n## 2.0.0", false),
            (
                "- New:\n\n  ```\n  example\n\n## 2.0.0\n\n```\ncode\n```",
                false,
            ),
            ("```a``` b\n## 2.0.0\n```", false),
            // Up to three spaces make no difference, and more of them no fence.
            ("   ```\n## 2.0.0\n ```", true),
            ("    ```\n## 2.0.0\n    ```", false),
            ("\t```\n## 2.0.0\n\t```", false),
            ("```\n    ```\n## 2.0.0\n```", true),
            ("    ## 0.1.0\n\n## 2.0.0", false),
            // In a list, the text of the item is where it starts.
            ("- ```\n  ## 2.0.0\n  ```", true),
            ("10. New:\n\n    ```\n    ## 2.0.0\n    ```", true),
            ("- New:\n  - Sub:\n\n    ```\n    ## 2.0.0\n    ```", true),
            ("- New:\n  ```\n## 2.0.0", false),
            ("- New\n\nText.\n\n  ```\n## 2.0.0\n  ```", true),
        ] {
            let text = format!("# Changelog\n\n{block}\n\n## 1.0.0\n\n- Old\n");
            let first = if is_code { "## 1.0.0" } else { "## 2.0.0" };
            assert_eq!(find_version_header(&text), text.find(first), "{block}");
            assert_eq!(
                changelog_entry(&text, "v1.0.0"),
                Some("## 1.0.0\n\n- Old"),
                "{block}"
            );
        }
    }

    #[test]
    fn test_validate_generate_options_rejects_head_github_release() {
        let opts = GenerateOptions {
            github_release: true,
            ..test_opts("HEAD")
        };

        let err = validate_generate_options(&opts).unwrap_err().to_string();
        assert!(err.contains(
            "--github-release cannot be used with HEAD because HEAD is an unreleased changelog target. Use --changelog, or generate notes for a real tag."
        ));
    }

    #[test]
    fn test_validate_generate_options_allows_head_changelog() {
        let opts = GenerateOptions {
            changelog: true,
            ..test_opts("HEAD")
        };

        validate_generate_options(&opts).unwrap();
    }

    #[test]
    fn test_resolve_model_precedence_and_default() {
        let mut opts = test_opts("v1.0.0");
        let mut defaults = Defaults::default();

        assert_eq!(resolve_model(&opts, &defaults), "claude-opus-5-6");

        defaults.model = Some("config-model".into());
        assert_eq!(resolve_model(&opts, &defaults), "config-model");

        opts.model = Some("cli-model".into());
        assert_eq!(resolve_model(&opts, &defaults), "cli-model");
    }

    #[test]
    fn test_resolve_base_url_precedence_and_provider() {
        let mut opts = test_opts("v1.0.0");
        let mut defaults = Defaults::default();
        let resolve = |opts: &GenerateOptions, defaults: &Defaults, provider: &Provider| {
            resolve_base_url(
                opts,
                defaults,
                provider,
                Some("https://env.example/v1".into()),
            )
        };

        assert_eq!(
            resolve_base_url(&opts, &defaults, &Provider::OpenAI, None),
            None
        );
        assert_eq!(
            resolve_base_url(&opts, &defaults, &Provider::OpenAI, Some(String::new())),
            None
        );
        assert_eq!(
            resolve(&opts, &defaults, &Provider::OpenAI).as_deref(),
            Some("https://env.example/v1")
        );
        assert_eq!(resolve(&opts, &defaults, &Provider::Anthropic), None);

        defaults.base_url = Some(String::new());
        assert_eq!(
            resolve(&opts, &defaults, &Provider::OpenAI).as_deref(),
            Some("https://env.example/v1")
        );
        defaults.base_url = Some("https://config.example/v1".into());
        opts.base_url = Some(String::new());
        assert_eq!(
            resolve(&opts, &defaults, &Provider::OpenAI).as_deref(),
            Some("https://config.example/v1")
        );
        opts.base_url = Some("https://cli.example/v1".into());
        assert_eq!(
            resolve(&opts, &defaults, &Provider::OpenAI).as_deref(),
            Some("https://cli.example/v1")
        );
        assert_eq!(
            resolve(&opts, &defaults, &Provider::Anthropic).as_deref(),
            Some("https://cli.example/v1")
        );
    }

    #[tokio::test]
    async fn test_run_rejects_head_github_release_before_context() {
        let opts = GenerateOptions {
            github_release: true,
            config: Some(PathBuf::from(
                "/tmp/communique-missing-config-for-validation.toml",
            )),
            ..test_opts("HEAD")
        };

        let err = run(opts).await.unwrap_err().to_string();
        assert!(err.contains(
            "--github-release cannot be used with HEAD because HEAD is an unreleased changelog target. Use --changelog, or generate notes for a real tag."
        ));
    }

    #[test]
    fn test_normalize_release_title_uses_unreleased_display_tag_for_head() {
        let title = normalize_release_title("HEAD - Draft changes".into(), "Unreleased", "HEAD");
        assert_eq!(title, "Unreleased: Draft changes");
        assert!(!title.starts_with("HEAD:"));
    }

    #[test]
    fn test_normalize_release_title_bare_unreleased_uses_changes() {
        let title = normalize_release_title("Unreleased".into(), "Unreleased", "HEAD");
        assert_eq!(title, "Unreleased: changes");

        let tagged = normalize_release_title("v1.0.0".into(), "v1.0.0", "v1.0.0");
        assert_eq!(tagged, "v1.0.0: v1.0.0");
    }

    #[test]
    fn test_normalize_release_title_preserves_tagged_behavior() {
        let title = normalize_release_title("v1.2.3 - Feature release".into(), "v1.2.3", "v1.2.3");
        assert_eq!(title, "v1.2.3: Feature release");
    }

    #[test]
    fn test_normalize_release_title_does_not_strip_head_inside_word() {
        let title = normalize_release_title("HEADline feature".into(), "Unreleased", "HEAD");
        assert_eq!(title, "Unreleased: HEADline feature");
    }

    #[tokio::test]
    async fn test_generate_notes_basic() {
        let repo = TempRepo::new();
        repo.write_file("README.md", "# Hello");
        repo.commit("initial commit");
        repo.tag("v0.9.0");
        repo.write_file("src/main.rs", "fn main() {}");
        repo.commit("feat: add main");
        repo.tag("v1.0.0");

        let mock_client = MockLlmClient::new(vec![TurnResponse {
            tool_calls: vec![submit_tool_call(
                "### Added\n- Main function",
                "Initial Release",
                "First release.",
            )],
            text: None,
            stop_reason: StopReason::ToolUse,
            usage: fake_usage(),
        }]);

        let ctx = Context {
            repo_root: repo.path().to_path_buf(),
            repo: forge::Repo::github("test/repo"),
            tag: "v1.0.0".into(),
            target_commit: "v1.0.0".into(),
            prev_tag: "v0.9.0".into(),
            sources: vec![Source::Api(Box::new(mock_client))],
            workflow: Default::default(),
            rules: Default::default(),
            defaults: Defaults {
                verify_links: Some(false),
                ..Defaults::default()
            },
            system_extra: None,
            context: None,
            forge_client: None,
        };

        let job = Arc::new(ProgressJobBuilder::new().build());
        let parsed = generate_notes(&ctx, false, true, true, &job).await.unwrap();
        assert_eq!(parsed.release_title, "Initial Release");
        assert!(parsed.changelog.contains("Main function"));
    }

    #[tokio::test]
    async fn test_generate_notes_changelog_only() {
        let repo = TempRepo::new();
        repo.write_file("README.md", "# Hello");
        repo.commit("initial commit");
        repo.tag("v0.9.0");
        repo.write_file("src/main.rs", "fn main() {}");
        repo.commit("fix: repair main");
        repo.tag("v1.0.0");

        let mock_client = MockLlmClient::new(vec![TurnResponse {
            tool_calls: vec![ToolCall {
                id: "call_1".into(),
                name: "submit_release_notes".into(),
                input: json!({ "changelog": "## Fixed\n- Repaired main" }),
            }],
            text: None,
            stop_reason: StopReason::ToolUse,
            usage: fake_usage(),
        }]);

        let ctx = Context {
            repo_root: repo.path().to_path_buf(),
            repo: forge::Repo::github("test/repo"),
            tag: "v1.0.0".into(),
            target_commit: "v1.0.0".into(),
            prev_tag: "v0.9.0".into(),
            sources: vec![Source::Api(Box::new(mock_client))],
            workflow: Default::default(),
            rules: Default::default(),
            defaults: Defaults {
                verify_links: Some(false),
                ..Defaults::default()
            },
            system_extra: None,
            context: None,
            forge_client: None,
        };

        let job = Arc::new(ProgressJobBuilder::new().build());
        let parsed = generate_notes(&ctx, false, false, true, &job)
            .await
            .unwrap();
        assert_eq!(parsed.changelog, "## Fixed\n- Repaired main");
        assert!(parsed.release_title.is_empty());
        assert!(parsed.release_body.is_empty());
    }

    #[tokio::test]
    async fn test_generate_notes_with_github() {
        let repo = TempRepo::new();
        repo.write_file("README.md", "# Hello");
        repo.commit("initial");
        repo.tag("v0.9.0");
        repo.write_file("src/main.rs", "fn main() {}");
        repo.commit("feat: add feature (#1)");
        repo.tag("v1.0.0");

        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/repos/test/repo/releases/tags/v1.0.0"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id": 1, "tag_name": "v1.0.0", "name": "v1.0.0",
                "body": "Existing notes"
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/repos/test/repo/releases"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([
                {"id": 2, "tag_name": "v0.9.0", "name": "v0.9.0", "body": "Previous notes"}
            ])))
            .mount(&server)
            .await;

        let gh = gh_client("test-token", &server.uri());

        let mock_client = MockLlmClient::new(vec![TurnResponse {
            tool_calls: vec![submit_tool_call("### Added\n- Feature", "Title", "Body")],
            text: None,
            stop_reason: StopReason::ToolUse,
            usage: fake_usage(),
        }]);

        let ctx = Context {
            repo_root: repo.path().to_path_buf(),
            repo: forge::Repo::github("test/repo"),
            tag: "v1.0.0".into(),
            target_commit: "v1.0.0".into(),
            prev_tag: "v0.9.0".into(),
            sources: vec![Source::Api(Box::new(mock_client))],
            workflow: Default::default(),
            rules: Default::default(),
            defaults: Defaults {
                verify_links: Some(false),
                ..Defaults::default()
            },
            system_extra: Some("Extra instructions".into()),
            context: Some("Test project".into()),
            forge_client: Some(gh),
        };

        let job = Arc::new(ProgressJobBuilder::new().build());
        let parsed = generate_notes(&ctx, false, true, true, &job).await.unwrap();
        assert_eq!(parsed.release_title, "Title");
        assert_eq!(parsed.release_body, "Body");
    }

    #[tokio::test]
    async fn test_publish_updates_release() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/repos/test/repo/releases/tags/v1.0.0"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id": 42, "tag_name": "v1.0.0", "name": "v1.0.0", "body": "old"
            })))
            .mount(&server)
            .await;
        Mock::given(method("PATCH"))
            .and(path("/repos/test/repo/releases/42"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": 42})))
            .expect(1)
            .mount(&server)
            .await;

        let gh = gh_client("test-token", &server.uri());

        let ctx = Context {
            repo_root: PathBuf::from("/tmp"),
            repo: forge::Repo::github("test/repo"),
            tag: "v1.0.0".into(),
            target_commit: "v1.0.0".into(),
            prev_tag: "v0.9.0".into(),
            sources: vec![Source::Api(Box::new(MockLlmClient::new(vec![])))],
            workflow: Default::default(),
            rules: Default::default(),
            defaults: Defaults::default(),
            system_extra: None,
            context: None,
            forge_client: Some(gh),
        };

        let opts = GenerateOptions {
            github_release: true,
            dry_run: false,
            ..test_opts("v1.0.0")
        };

        let parsed = ParsedOutput {
            changelog: "changes".into(),
            release_title: "Title".into(),
            release_body: "Body".into(),
            review: crate::workflow::Review::default(),
            usage: Usage::default(),
        };

        let job = Arc::new(ProgressJobBuilder::new().build());
        publish(&opts, &ctx, &parsed, &job).await.unwrap();
        // wiremock expect(1) verifies PATCH was called
    }

    #[tokio::test]
    async fn gitlab_publish_requires_the_remote_tag_to_match() {
        let server = MockServer::start().await;
        let tags = "/api/v4/projects/group%2Fproj/repository/tags/v1.0.0";
        Mock::given(method("GET"))
            .and(path(tags))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "commit": {"id": "b".repeat(40)}
            })))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/api/v4/projects/group%2Fproj/releases"))
            .respond_with(ResponseTemplate::new(201).set_body_json(json!({})))
            .expect(0)
            .mount(&server)
            .await;
        let gl = ForgeClient::GitLab(
            crate::gitlab::GitLabClient::new(
                "t".into(),
                "group/proj",
                &format!("{}/api/v4", server.uri()),
            )
            .unwrap(),
        );
        let ctx = Context {
            repo_root: PathBuf::from("/tmp"),
            repo: forge::Repo::gitlab("group/proj", &server.uri()),
            tag: "v1.0.0".into(),
            target_commit: "a".repeat(40),
            prev_tag: "v0.9.0".into(),
            sources: vec![Source::Api(Box::new(MockLlmClient::new(vec![])))],
            workflow: Default::default(),
            rules: Default::default(),
            defaults: Defaults::default(),
            system_extra: None,
            context: None,
            forge_client: Some(gl),
        };
        let opts = GenerateOptions {
            gitlab_release: true,
            dry_run: false,
            ..test_opts("v1.0.0")
        };
        let job = Arc::new(ProgressJobBuilder::new().build());
        let err = publish(&opts, &ctx, &test_parsed_output("Change"), &job)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("points to"), "{err}");
    }

    #[tokio::test]
    async fn test_publish_dry_run_skips_update() {
        let ctx = Context {
            repo_root: PathBuf::from("/tmp"),
            repo: forge::Repo::github("test/repo"),
            tag: "v1.0.0".into(),
            target_commit: "v1.0.0".into(),
            prev_tag: "v0.9.0".into(),
            sources: vec![Source::Api(Box::new(MockLlmClient::new(vec![])))],
            workflow: Default::default(),
            rules: Default::default(),
            defaults: Defaults::default(),
            system_extra: None,
            context: None,
            forge_client: None,
        };

        let opts = GenerateOptions {
            github_release: true,
            dry_run: true,
            ..test_opts("v1.0.0")
        };

        let parsed = ParsedOutput {
            changelog: "changes".into(),
            release_title: "Title".into(),
            release_body: "Body".into(),
            review: crate::workflow::Review::default(),
            usage: Usage::default(),
        };

        let job = Arc::new(ProgressJobBuilder::new().build());
        publish(&opts, &ctx, &parsed, &job).await.unwrap();
    }

    #[tokio::test]
    async fn test_publish_no_release_found() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/repos/test/repo/releases/tags/v1.0.0"))
            .respond_with(ResponseTemplate::new(404))
            .mount(&server)
            .await;
        // Fallback list endpoint also returns nothing matching
        Mock::given(method("GET"))
            .and(path("/repos/test/repo/releases"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
            .mount(&server)
            .await;

        let gh = gh_client("test-token", &server.uri());

        let ctx = Context {
            repo_root: PathBuf::from("/tmp"),
            repo: forge::Repo::github("test/repo"),
            tag: "v1.0.0".into(),
            target_commit: "v1.0.0".into(),
            prev_tag: "v0.9.0".into(),
            sources: vec![Source::Api(Box::new(MockLlmClient::new(vec![])))],
            workflow: Default::default(),
            rules: Default::default(),
            defaults: Defaults::default(),
            system_extra: None,
            context: None,
            forge_client: Some(gh),
        };

        let opts = GenerateOptions {
            github_release: true,
            dry_run: false,
            ..test_opts("v1.0.0")
        };

        let parsed = ParsedOutput {
            changelog: "changes".into(),
            release_title: "Title".into(),
            release_body: "Body".into(),
            review: crate::workflow::Review::default(),
            usage: Usage::default(),
        };

        let job = Arc::new(ProgressJobBuilder::new().build());
        // Should not error — just warns and skips
        publish(&opts, &ctx, &parsed, &job).await.unwrap();
    }

    #[test]
    fn test_read_changelog_entry_found() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("CHANGELOG.md"),
            "## [1.0.0]\n### Added\n- Feature\n\n## [0.9.0]\n### Fixed\n- Bug\n",
        )
        .unwrap();
        let entry = read_changelog_entry(dir.path(), "v1.0.0").unwrap();
        assert!(entry.contains("### Added"));
        assert!(entry.contains("Feature"));
        assert!(!entry.contains("0.9.0"));
    }

    #[test]
    fn test_read_changelog_entry_not_found() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("CHANGELOG.md"), "## [0.9.0]\n- old\n").unwrap();
        let entry = read_changelog_entry(dir.path(), "v2.0.0");
        assert!(entry.is_none());
    }

    #[test]
    fn test_read_changelog_entry_no_file() {
        let dir = tempfile::tempdir().unwrap();
        let entry = read_changelog_entry(dir.path(), "v1.0.0");
        assert!(entry.is_none());
    }

    #[test]
    fn test_read_changelog_entry_alt_format() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("CHANGELOG.md"),
            "## 1.0.0\n### Changed\n- Something\n",
        )
        .unwrap();
        let entry = read_changelog_entry(dir.path(), "v1.0.0").unwrap();
        assert!(entry.contains("### Changed"));
    }

    #[test]
    fn test_read_changelog_entry_allows_level_two_categories() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("CHANGELOG.md"),
            "## [1.0.0]\n## Added\n- Feature\n\n## Fixed\n- Bug\n\n## [0.9.0]\n## Fixed\n- Old\n",
        )
        .unwrap();

        let entry = read_changelog_entry(dir.path(), "v1.0.0").unwrap();
        assert!(entry.contains("## Added"));
        assert!(entry.contains("## Fixed\n- Bug"));
        assert!(!entry.contains("0.9.0"));
    }

    #[test]
    fn test_read_unreleased_section_bracketed() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("CHANGELOG.md"),
            "# Changelog\n\n## [Unreleased]\n\n### Changed\n- Draft\n\n## [1.0.0]\n- Old\n",
        )
        .unwrap();

        let entry = read_unreleased_section(dir.path()).unwrap().unwrap();
        assert_eq!(entry, "### Changed\n- Draft");
        assert!(!entry.contains("1.0.0"));
    }

    #[test]
    fn test_read_unreleased_section_plain() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("CHANGELOG.md"),
            "# Changelog\n\n## Unreleased\n\n### Fixed\n- Draft bug\n\n## 1.0.0\n- Old\n",
        )
        .unwrap();

        let entry = read_unreleased_section(dir.path()).unwrap().unwrap();
        assert_eq!(entry, "### Fixed\n- Draft bug");
    }

    #[test]
    fn test_read_unreleased_section_missing_file_or_section() {
        let dir = tempfile::tempdir().unwrap();
        assert!(read_unreleased_section(dir.path()).unwrap().is_none());

        std::fs::write(
            dir.path().join("CHANGELOG.md"),
            "# Changelog\n\n## [1.0.0]\n- Old\n",
        )
        .unwrap();
        assert!(read_unreleased_section(dir.path()).unwrap().is_none());
    }

    #[tokio::test]
    async fn test_e2e_tool_use_then_submit() {
        let repo = TempRepo::new();
        repo.write_file("README.md", "# My Project\nA cool tool.");
        repo.commit("initial commit");
        repo.tag("v0.9.0");
        repo.write_file("src/main.rs", "fn main() {}");
        repo.commit("feat: add main");
        repo.tag("v1.0.0");

        let mock_client = MockLlmClient::new(vec![
            // Turn 1: LLM asks to read a file — dispatched against real repo
            TurnResponse {
                tool_calls: vec![ToolCall {
                    id: "call_1".into(),
                    name: "read_file".into(),
                    input: json!({"path": "README.md"}),
                }],
                text: None,
                stop_reason: StopReason::ToolUse,
                usage: fake_usage(),
            },
            // Turn 2: LLM submits release notes
            TurnResponse {
                tool_calls: vec![submit_tool_call(
                    "### Added\n- Main function",
                    "v1.0.0",
                    "First release with main entry point.",
                )],
                text: None,
                stop_reason: StopReason::ToolUse,
                usage: fake_usage(),
            },
        ]);

        let ctx = Context {
            repo_root: repo.path().to_path_buf(),
            repo: forge::Repo::github("test/repo"),
            tag: "v1.0.0".into(),
            target_commit: "v1.0.0".into(),
            prev_tag: "v0.9.0".into(),
            sources: vec![Source::Api(Box::new(mock_client))],
            workflow: Default::default(),
            rules: Default::default(),
            defaults: Defaults {
                verify_links: Some(false),
                ..Defaults::default()
            },
            system_extra: None,
            context: None,
            forge_client: None,
        };

        let job = Arc::new(ProgressJobBuilder::new().build());
        let parsed = generate_notes(&ctx, false, true, true, &job).await.unwrap();
        assert_eq!(parsed.release_title, "v1.0.0");
        assert!(parsed.release_body.contains("main entry point"));
    }

    #[tokio::test]
    async fn test_e2e_multiple_tools_then_submit() {
        let repo = TempRepo::new();
        repo.write_file("README.md", "# Project");
        repo.write_file("src/main.rs", "fn main() { println!(\"hello\"); }");
        repo.commit("initial");
        repo.tag("v0.9.0");
        repo.write_file("src/lib.rs", "pub fn greet() {}");
        repo.commit("feat: add greeting lib");
        repo.tag("v1.0.0");

        let mock_client = MockLlmClient::new(vec![
            // Turn 1: list_files + grep (concurrent tool dispatch)
            TurnResponse {
                tool_calls: vec![
                    ToolCall {
                        id: "call_1".into(),
                        name: "list_files".into(),
                        input: json!({}),
                    },
                    ToolCall {
                        id: "call_2".into(),
                        name: "grep".into(),
                        input: json!({"pattern": "fn main"}),
                    },
                ],
                text: None,
                stop_reason: StopReason::ToolUse,
                usage: fake_usage(),
            },
            // Turn 2: git_show + get_commits (concurrent tool dispatch)
            TurnResponse {
                tool_calls: vec![
                    ToolCall {
                        id: "call_3".into(),
                        name: "git_show".into(),
                        input: json!({"ref": "HEAD"}),
                    },
                    ToolCall {
                        id: "call_4".into(),
                        name: "get_commits".into(),
                        input: json!({}),
                    },
                ],
                text: None,
                stop_reason: StopReason::ToolUse,
                usage: fake_usage(),
            },
            // Turn 3: submit
            TurnResponse {
                tool_calls: vec![submit_tool_call(
                    "### Added\n- Greeting library",
                    "v1.0.0",
                    "Added greeting functionality.",
                )],
                text: None,
                stop_reason: StopReason::ToolUse,
                usage: fake_usage(),
            },
        ]);

        let ctx = Context {
            repo_root: repo.path().to_path_buf(),
            repo: forge::Repo::github("test/repo"),
            tag: "v1.0.0".into(),
            target_commit: "v1.0.0".into(),
            prev_tag: "v0.9.0".into(),
            sources: vec![Source::Api(Box::new(mock_client))],
            workflow: Default::default(),
            rules: Default::default(),
            defaults: Defaults {
                verify_links: Some(false),
                ..Defaults::default()
            },
            system_extra: None,
            context: None,
            forge_client: None,
        };

        let job = Arc::new(ProgressJobBuilder::new().build());
        let parsed = generate_notes(&ctx, false, true, true, &job).await.unwrap();
        assert_eq!(parsed.release_title, "v1.0.0");
        assert!(parsed.release_body.contains("greeting"));
    }

    #[tokio::test]
    async fn test_e2e_with_github() {
        let repo = TempRepo::new();
        repo.write_file("README.md", "# Hello");
        repo.commit("initial");
        repo.tag("v0.9.0");
        repo.write_file("src/feature.rs", "pub fn feature() {}");
        repo.commit("feat: add feature (#1)");
        repo.tag("v1.0.0");

        let server = MockServer::start().await;

        // Release lookup
        Mock::given(method("GET"))
            .and(path("/repos/test/repo/releases/tags/v1.0.0"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id": 1, "tag_name": "v1.0.0", "name": "v1.0.0",
                "body": "Existing notes"
            })))
            .mount(&server)
            .await;

        // Release list for style matching
        Mock::given(method("GET"))
            .and(path("/repos/test/repo/releases"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([
                {"id": 2, "tag_name": "v0.9.0", "name": "v0.9.0", "body": "Previous notes"}
            ])))
            .mount(&server)
            .await;

        // PR details (get_pr tool)
        Mock::given(method("GET"))
            .and(path("/repos/test/repo/pulls/1"))
            .and(header("Accept", "application/vnd.github+json"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "number": 1,
                "title": "Add feature",
                "body": "Adds a new feature",
                "user": {"login": "dev"},
                "labels": [{"name": "enhancement"}]
            })))
            .mount(&server)
            .await;

        // PR diff (get_pr_diff tool)
        Mock::given(method("GET"))
            .and(path("/repos/test/repo/pulls/1"))
            .and(header("Accept", "application/vnd.github.v3.diff"))
            .respond_with(ResponseTemplate::new(200).set_body_string(
                "diff --git a/src/feature.rs b/src/feature.rs\n+pub fn feature() {}",
            ))
            .mount(&server)
            .await;

        // Issue details (get_issue tool)
        Mock::given(method("GET"))
            .and(path("/repos/test/repo/issues/1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "number": 1,
                "title": "Feature request",
                "body": "Please add this feature",
                "state": "closed",
                "user": {"login": "requester"},
                "labels": [{"name": "enhancement"}]
            })))
            .mount(&server)
            .await;

        let gh = gh_client("test-token", &server.uri());

        let mock_client = MockLlmClient::new(vec![
            // Turn 1: get_pr + get_pr_diff (concurrent)
            TurnResponse {
                tool_calls: vec![
                    ToolCall {
                        id: "call_1".into(),
                        name: "get_pr".into(),
                        input: json!({"number": 1}),
                    },
                    ToolCall {
                        id: "call_2".into(),
                        name: "get_pr_diff".into(),
                        input: json!({"number": 1}),
                    },
                ],
                text: None,
                stop_reason: StopReason::ToolUse,
                usage: fake_usage(),
            },
            // Turn 2: get_issue
            TurnResponse {
                tool_calls: vec![ToolCall {
                    id: "call_3".into(),
                    name: "get_issue".into(),
                    input: json!({"number": 1}),
                }],
                text: None,
                stop_reason: StopReason::ToolUse,
                usage: fake_usage(),
            },
            // Turn 3: submit
            TurnResponse {
                tool_calls: vec![submit_tool_call(
                    "### Added\n- New feature (#1)",
                    "v1.0.0 - Feature Release",
                    "Added feature based on #1.",
                )],
                text: None,
                stop_reason: StopReason::ToolUse,
                usage: fake_usage(),
            },
        ]);

        let ctx = Context {
            repo_root: repo.path().to_path_buf(),
            repo: forge::Repo::github("test/repo"),
            tag: "v1.0.0".into(),
            target_commit: "v1.0.0".into(),
            prev_tag: "v0.9.0".into(),
            sources: vec![Source::Api(Box::new(mock_client))],
            workflow: Default::default(),
            rules: Default::default(),
            defaults: Defaults {
                verify_links: Some(false),
                ..Defaults::default()
            },
            system_extra: None,
            context: None,
            forge_client: Some(gh),
        };

        let job = Arc::new(ProgressJobBuilder::new().build());
        let parsed = generate_notes(&ctx, false, true, true, &job).await.unwrap();
        assert_eq!(parsed.release_title, "v1.0.0 - Feature Release");
        assert!(parsed.changelog.contains("feature"));
    }

    #[tokio::test]
    async fn test_e2e_publish_github_release() {
        let repo = TempRepo::new();
        repo.write_file("README.md", "# Project");
        repo.commit("initial");
        repo.tag("v0.9.0");
        repo.write_file("src/main.rs", "fn main() {}");
        repo.commit("feat: initial release");
        repo.tag("v1.0.0");

        let server = MockServer::start().await;

        // Release lookup (used by both generate_notes and publish)
        Mock::given(method("GET"))
            .and(path("/repos/test/repo/releases/tags/v1.0.0"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id": 42, "tag_name": "v1.0.0", "name": "v1.0.0",
                "body": "Draft release"
            })))
            .mount(&server)
            .await;

        // Release list for style matching
        Mock::given(method("GET"))
            .and(path("/repos/test/repo/releases"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
            .mount(&server)
            .await;

        // PATCH to update release — expect(1) verifies it's called
        Mock::given(method("PATCH"))
            .and(path("/repos/test/repo/releases/42"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": 42})))
            .expect(1)
            .mount(&server)
            .await;

        let gh = gh_client("test-token", &server.uri());

        let mock_client = MockLlmClient::new(vec![TurnResponse {
            tool_calls: vec![submit_tool_call(
                "### Added\n- Initial release",
                "v1.0.0",
                "First release.",
            )],
            text: None,
            stop_reason: StopReason::ToolUse,
            usage: fake_usage(),
        }]);

        let ctx = Context {
            repo_root: repo.path().to_path_buf(),
            repo: forge::Repo::github("test/repo"),
            tag: "v1.0.0".into(),
            target_commit: "v1.0.0".into(),
            prev_tag: "v0.9.0".into(),
            sources: vec![Source::Api(Box::new(mock_client))],
            workflow: Default::default(),
            rules: Default::default(),
            defaults: Defaults {
                verify_links: Some(false),
                ..Defaults::default()
            },
            system_extra: None,
            context: None,
            forge_client: Some(gh),
        };

        let opts = GenerateOptions {
            github_release: true,
            dry_run: false,
            ..test_opts("v1.0.0")
        };

        let job = Arc::new(ProgressJobBuilder::new().build());
        let parsed = generate_notes(&ctx, false, true, true, &job).await.unwrap();
        publish(&opts, &ctx, &parsed, &job).await.unwrap();
        // wiremock expect(1) verifies PATCH was called
    }

    #[tokio::test]
    async fn test_e2e_usage_accumulation() {
        let repo = TempRepo::new();
        repo.write_file("README.md", "# Hello");
        repo.commit("initial");
        repo.tag("v0.9.0");
        repo.write_file("src/main.rs", "fn main() {}");
        repo.commit("feat: add main");
        repo.tag("v1.0.0");

        let mock_client = MockLlmClient::new(vec![
            // Turn 1: read a file with non-zero usage
            TurnResponse {
                tool_calls: vec![ToolCall {
                    id: "call_1".into(),
                    name: "read_file".into(),
                    input: json!({"path": "README.md"}),
                }],
                text: None,
                stop_reason: StopReason::ToolUse,
                usage: fake_usage_with(100, 50),
            },
            // Turn 2: submit with non-zero usage
            TurnResponse {
                tool_calls: vec![submit_tool_call(
                    "### Added\n- Main function",
                    "v1.0.0",
                    "Release notes.",
                )],
                text: None,
                stop_reason: StopReason::ToolUse,
                usage: fake_usage_with(150, 75),
            },
        ]);

        let ctx = Context {
            repo_root: repo.path().to_path_buf(),
            repo: forge::Repo::github("test/repo"),
            tag: "v1.0.0".into(),
            target_commit: "v1.0.0".into(),
            prev_tag: "v0.9.0".into(),
            sources: vec![Source::Api(Box::new(mock_client))],
            workflow: Default::default(),
            rules: Default::default(),
            defaults: Defaults {
                verify_links: Some(false),
                ..Defaults::default()
            },
            system_extra: None,
            context: None,
            forge_client: None,
        };

        let job = Arc::new(ProgressJobBuilder::new().build());
        let parsed = generate_notes(&ctx, false, true, true, &job).await.unwrap();
        assert_eq!(parsed.usage.input_tokens, 250);
        assert_eq!(parsed.usage.output_tokens, 125);
    }

    #[test]
    fn test_split_changelog_small() {
        let content =
            "# Changelog\n\n## [Unreleased]\n\n## [1.0.0] - 2025-01-01\n### Added\n- Feature\n";
        let (head, tail) = split_changelog(content, 3);
        assert_eq!(head, content);
        assert_eq!(tail, "");
    }

    #[test]
    fn test_split_changelog_large() {
        let content = "\
# Changelog

## [Unreleased]

## [3.0.0] - 2025-03-01
### Added
- Three

## [2.0.0] - 2025-02-01
### Added
- Two

## [1.0.0] - 2025-01-01
### Added
- One

## [0.9.0] - 2024-12-01
### Fixed
- Zero nine
";
        let (head, tail) = split_changelog(content, 3);
        assert!(head.contains("[3.0.0]"));
        assert!(head.contains("[2.0.0]"));
        assert!(head.contains("[1.0.0]"));
        assert!(!head.contains("[0.9.0]"));
        assert!(tail.contains("[0.9.0]"));
    }

    #[test]
    fn test_split_changelog_ignores_level_two_categories() {
        let content = "\
# Changelog

## [Unreleased]

## [3.0.0] - 2025-03-01
## Added
- Three

## Fixed
- Three fix

## [2.0.0] - 2025-02-01
## Added
- Two

## [1.0.0] - 2025-01-01
## Added
- One

## [0.9.0] - 2024-12-01
## Fixed
- Zero nine
";

        let (head, tail) = split_changelog(content, 3);
        assert!(head.contains("## Added\n- Three"));
        assert!(head.contains("## Fixed\n- Three fix"));
        assert!(head.contains("[1.0.0]"));
        assert!(!head.contains("[0.9.0]"));
        assert!(tail.starts_with("## [0.9.0]"));
    }

    #[test]
    fn test_split_changelog_ignores_digit_leading_non_versions() {
        let content = "\
# Changelog

## [Unreleased]

## [3.0.0]
- Three

## 2024 Retrospective
- Not a version

## 1st Quarter Updates
- Not a version either

## [2.0.0]
- Two

## [1.0.0]
- One

## [0.9.0]
- Zero nine
";

        let (head, tail) = split_changelog(content, 3);
        assert!(head.contains("2024 Retrospective"));
        assert!(head.contains("1st Quarter Updates"));
        assert!(!head.contains("[0.9.0]"));
        assert!(tail.starts_with("## [0.9.0]"));
    }

    #[test]
    fn test_repair_changelog_section_boundaries() {
        let content = "- Fix one ([#1](https://github.com/jdx/communique/pull/1))## [1.0.0]\n## Fixed\n- Old ([#0](https://github.com/jdx/communique/pull/0))## [0.9.0]\n";

        let repaired = repair_changelog_section_boundaries(content);

        assert!(repaired.contains("pull/1))\n\n## [1.0.0]"));
        assert!(repaired.contains("pull/0))\n\n## [0.9.0]"));
    }

    #[test]
    fn test_repair_changelog_section_boundaries_ignores_non_versions() {
        let content = "- Fixed `pattern()## anchor` without changing inline code\n- Also fixed link text)## not a version\n";

        let repaired = repair_changelog_section_boundaries(content);

        assert_eq!(repaired, content);
    }

    #[test]
    fn test_replace_unreleased_section_bracketed_preserves_tail() {
        let existing = "# Changelog\n\n## [Unreleased]\n\n### Changed\n- Old draft\n\n## [1.0.0] - 2025-01-01\n### Added\n- Old release\n";
        let updated = replace_unreleased_section(existing, "### Added\n- New draft").unwrap();

        assert_eq!(
            updated,
            "# Changelog\n\n## [Unreleased]\n\n### Added\n- New draft\n\n## [1.0.0] - 2025-01-01\n### Added\n- Old release\n"
        );
    }

    #[test]
    fn test_replace_unreleased_section_plain_preserves_header() {
        let existing = "# Changelog\n\n## Unreleased\n\n- Old draft\n";
        let updated = replace_unreleased_section(existing, "### Fixed\n- New fix").unwrap();

        assert_eq!(
            updated,
            "# Changelog\n\n## Unreleased\n\n### Fixed\n- New fix\n"
        );
    }

    #[test]
    fn test_replace_unreleased_section_allows_level_two_categories() {
        let existing = "# Changelog\n\n## [Unreleased]\n\n## Added\n- thing 1\n\n## Fixed\n- thing 2\n\n## [1.0.0] - 2026-01-01\n- old release\n";
        let updated = replace_unreleased_section(existing, "## Added\n- replacement").unwrap();

        assert_eq!(
            updated,
            "# Changelog\n\n## [Unreleased]\n\n## Added\n- replacement\n\n## [1.0.0] - 2026-01-01\n- old release\n"
        );
        assert!(!updated.contains("thing 1"));
        assert!(!updated.contains("thing 2"));
    }

    #[test]
    fn test_replace_unreleased_section_stops_at_unbracketed_v_version() {
        let existing =
            "# Changelog\n\n## [Unreleased]\n\n## Added\n- old draft\n\n## v1.0.0\n- old release\n";
        let updated = replace_unreleased_section(existing, "## Fixed\n- replacement").unwrap();

        assert_eq!(
            updated,
            "# Changelog\n\n## [Unreleased]\n\n## Fixed\n- replacement\n\n## v1.0.0\n- old release\n"
        );
        assert!(!updated.contains("old draft"));
    }

    #[test]
    fn test_replace_unreleased_section_preserves_linked_header() {
        let existing = "# Changelog\n\n## [Unreleased](https://example.com/compare/v1.0.0...HEAD)\n\n- Old draft\n";
        let updated = replace_unreleased_section(existing, "- New draft").unwrap();

        assert_eq!(
            updated,
            "# Changelog\n\n## [Unreleased](https://example.com/compare/v1.0.0...HEAD)\n\n- New draft\n"
        );
    }

    #[test]
    fn test_replace_unreleased_section_errors_without_unreleased_header() {
        let err = replace_unreleased_section("# Changelog\n\n## [1.0.0]\n- Old\n", "- New")
            .unwrap_err()
            .to_string();

        assert!(err.contains("does not contain ## [Unreleased] or ## Unreleased"));
    }

    #[test]
    fn test_replace_unreleased_section_errors_on_duplicate_unreleased_headers() {
        let err = replace_unreleased_section(
            "# Changelog\n\n## [Unreleased]\n\n## Unreleased\n",
            "- New",
        )
        .unwrap_err()
        .to_string();

        assert!(err.contains("multiple Unreleased sections"));
    }

    #[test]
    fn test_replace_unreleased_section_removes_forbidden_target_headers() {
        let existing = "# Changelog\n\n## [Unreleased]\n\n- Old\n";
        let updated = replace_unreleased_section(existing, "## [HEAD]\n### Added\n- New").unwrap();

        assert!(!updated.contains("## [HEAD]"));
        assert!(!updated.contains("## HEAD"));
        assert!(updated.contains("### Added\n- New"));
    }

    #[test]
    fn test_normalize_generated_changelog_body_removes_linked_head_header() {
        let body = normalize_generated_changelog_body(
            "## [HEAD](https://example.com/compare/v1.0.0...HEAD)\n## Added\n- New",
        );

        assert_eq!(body, "## Added\n- New");
    }

    #[tokio::test]
    async fn test_update_changelog_head_updates_unreleased_in_place() {
        let repo = TempRepo::new();
        let original = "# Changelog\n\nIntro text.\n\n## [Unreleased]\n\n### Changed\n- Old draft\n\n## [0.1.0] - 2026-01-01\n### Added\n- Initial release\n";
        repo.write_file("CHANGELOG.md", original);

        let ctx = test_context(repo.path().to_path_buf(), "HEAD", "v0.1.0");
        let parsed = test_parsed_output("### Added\n- New draft");
        let job = Arc::new(ProgressJobBuilder::new().build());

        update_changelog(&ctx, &parsed, false, &job).await.unwrap();

        let result = std::fs::read_to_string(repo.path().join("CHANGELOG.md")).unwrap();
        assert!(result.contains("Intro text."));
        assert!(result.contains("## [Unreleased]\n\n### Added\n- New draft"));
        assert!(result.contains("## [0.1.0] - 2026-01-01\n### Added\n- Initial release"));
        assert!(!result.contains("## [HEAD]"));
        assert!(!result.contains("## HEAD"));
    }

    #[tokio::test]
    async fn test_update_changelog_head_creates_missing_file() {
        let repo = TempRepo::new();
        let ctx = test_context(repo.path().to_path_buf(), "HEAD", "v0.1.0");
        let parsed = test_parsed_output("### Added\n- New draft");
        let job = Arc::new(ProgressJobBuilder::new().build());

        update_changelog(&ctx, &parsed, false, &job).await.unwrap();

        let result = std::fs::read_to_string(repo.path().join("CHANGELOG.md")).unwrap();
        assert_eq!(
            result,
            "# Changelog\n\n## [Unreleased]\n\n### Added\n- New draft\n"
        );
    }

    #[tokio::test]
    async fn test_update_changelog_head_errors_without_unreleased_header() {
        let repo = TempRepo::new();
        repo.write_file("CHANGELOG.md", "# Changelog\n\n## [0.1.0]\n- Old\n");
        let ctx = test_context(repo.path().to_path_buf(), "HEAD", "v0.1.0");
        let parsed = test_parsed_output("### Added\n- New draft");
        let job = Arc::new(ProgressJobBuilder::new().build());

        let err = update_changelog(&ctx, &parsed, false, &job)
            .await
            .unwrap_err()
            .to_string();

        assert!(err.contains("does not contain ## [Unreleased] or ## Unreleased"));
    }

    #[tokio::test]
    async fn test_update_changelog_head_dry_run_leaves_file_unchanged() {
        let repo = TempRepo::new();
        let original = "# Changelog\n\n## [Unreleased]\n\n### Changed\n- Old draft\n";
        repo.write_file("CHANGELOG.md", original);
        let ctx = test_context(repo.path().to_path_buf(), "HEAD", "v0.1.0");
        let parsed = test_parsed_output("### Added\n- New draft");
        let job = Arc::new(ProgressJobBuilder::new().build());

        update_changelog(&ctx, &parsed, true, &job).await.unwrap();

        let result = std::fs::read_to_string(repo.path().join("CHANGELOG.md")).unwrap();
        assert_eq!(result, original);
    }

    #[tokio::test]
    async fn test_update_changelog_insert() {
        let repo = TempRepo::new();
        repo.write_file(
            "CHANGELOG.md",
            "# Changelog\n\n## [Unreleased]\n\n## [0.9.0] - 2025-01-01\n### Fixed\n- Bug\n",
        );
        repo.commit("initial");
        repo.tag("v0.9.0");
        repo.write_file("src/main.rs", "fn main() {}");
        repo.commit("feat: add main");
        repo.tag("v1.0.0");

        let updated_head = "\
# Changelog

## [Unreleased]

## [1.0.0] - 2025-02-12
### Added
- Main function

## [0.9.0] - 2025-01-01
### Fixed
- Bug
";

        let mock_client = MockLlmClient::new(vec![TurnResponse {
            tool_calls: vec![],
            text: Some(updated_head.to_string()),
            stop_reason: StopReason::EndTurn,
            usage: fake_usage_with(200, 100),
        }]);

        let ctx = Context {
            repo_root: repo.path().to_path_buf(),
            repo: forge::Repo::github("test/repo"),
            tag: "v1.0.0".into(),
            target_commit: "v1.0.0".into(),
            prev_tag: "v0.9.0".into(),
            sources: vec![Source::Api(Box::new(mock_client))],
            workflow: Default::default(),
            rules: Default::default(),
            defaults: Defaults::default(),
            system_extra: None,
            context: None,
            forge_client: None,
        };

        let parsed = ParsedOutput {
            changelog: "### Added\n- Main function".into(),
            release_title: "v1.0.0".into(),
            release_body: "Release notes.".into(),
            review: crate::workflow::Review::default(),
            usage: Usage::default(),
        };

        let job = Arc::new(ProgressJobBuilder::new().build());
        update_changelog(&ctx, &parsed, false, &job).await.unwrap();

        let result = std::fs::read_to_string(repo.path().join("CHANGELOG.md")).unwrap();
        assert!(result.contains("[1.0.0]"));
        assert!(result.contains("Main function"));
        assert!(result.contains("[0.9.0]"));
    }

    #[tokio::test]
    async fn test_update_changelog_new_file() {
        let repo = TempRepo::new();
        repo.write_file("README.md", "# Hello");
        repo.commit("initial");
        repo.tag("v0.9.0");
        repo.write_file("src/main.rs", "fn main() {}");
        repo.commit("feat: add main");
        repo.tag("v1.0.0");

        // No CHANGELOG.md exists
        let updated = "\
# Changelog

## [Unreleased]

## [1.0.0] - 2025-02-12
### Added
- Main function
";

        let mock_client = MockLlmClient::new(vec![TurnResponse {
            tool_calls: vec![],
            text: Some(updated.to_string()),
            stop_reason: StopReason::EndTurn,
            usage: fake_usage(),
        }]);

        let ctx = Context {
            repo_root: repo.path().to_path_buf(),
            repo: forge::Repo::github("test/repo"),
            tag: "v1.0.0".into(),
            target_commit: "v1.0.0".into(),
            prev_tag: "v0.9.0".into(),
            sources: vec![Source::Api(Box::new(mock_client))],
            workflow: Default::default(),
            rules: Default::default(),
            defaults: Defaults::default(),
            system_extra: None,
            context: None,
            forge_client: None,
        };

        let parsed = ParsedOutput {
            changelog: "### Added\n- Main function".into(),
            release_title: "v1.0.0".into(),
            release_body: "Body.".into(),
            review: crate::workflow::Review::default(),
            usage: Usage::default(),
        };

        let job = Arc::new(ProgressJobBuilder::new().build());
        update_changelog(&ctx, &parsed, false, &job).await.unwrap();

        let result = std::fs::read_to_string(repo.path().join("CHANGELOG.md")).unwrap();
        assert!(result.contains("[1.0.0]"));
        assert!(result.contains("Main function"));
    }

    #[tokio::test]
    async fn test_update_changelog_dry_run() {
        let repo = TempRepo::new();
        let original = "# Changelog\n\n## [Unreleased]\n";
        repo.write_file("CHANGELOG.md", original);
        repo.commit("initial");
        repo.tag("v0.9.0");
        repo.write_file("src/main.rs", "fn main() {}");
        repo.commit("feat: add main");
        repo.tag("v1.0.0");

        let mock_client = MockLlmClient::new(vec![TurnResponse {
            tool_calls: vec![],
            text: Some("# Changelog\n\n## [Unreleased]\n\n## [1.0.0]\n### Added\n- Stuff\n".into()),
            stop_reason: StopReason::EndTurn,
            usage: fake_usage(),
        }]);

        let ctx = Context {
            repo_root: repo.path().to_path_buf(),
            repo: forge::Repo::github("test/repo"),
            tag: "v1.0.0".into(),
            target_commit: "v1.0.0".into(),
            prev_tag: "v0.9.0".into(),
            sources: vec![Source::Api(Box::new(mock_client))],
            workflow: Default::default(),
            rules: Default::default(),
            defaults: Defaults::default(),
            system_extra: None,
            context: None,
            forge_client: None,
        };

        let parsed = ParsedOutput {
            changelog: "### Added\n- Stuff".into(),
            release_title: "v1.0.0".into(),
            release_body: "Body.".into(),
            review: crate::workflow::Review::default(),
            usage: Usage::default(),
        };

        let job = Arc::new(ProgressJobBuilder::new().build());
        update_changelog(&ctx, &parsed, true, &job).await.unwrap();

        // File should be unchanged
        let result = std::fs::read_to_string(repo.path().join("CHANGELOG.md")).unwrap();
        assert_eq!(result, original);
    }

    #[tokio::test]
    async fn test_update_changelog_with_tail() {
        let repo = TempRepo::new();
        let content = "\
# Changelog

## [Unreleased]

## [3.0.0] - 2025-03-01
### Added
- Three

## [2.0.0] - 2025-02-01
### Added
- Two

## [1.0.0] - 2025-01-01
### Added
- One

## [0.9.0] - 2024-12-01
### Fixed
- Zero nine
";
        repo.write_file("CHANGELOG.md", content);
        repo.commit("initial");
        repo.tag("v3.0.0");
        repo.write_file("src/main.rs", "fn main() {}");
        repo.commit("feat: new feature");
        repo.tag("v4.0.0");

        // LLM returns updated head with new version inserted
        let updated_head = "\
# Changelog

## [Unreleased]

## [4.0.0] - 2025-04-01
### Added
- New feature

## [3.0.0] - 2025-03-01
### Added
- Three

## [2.0.0] - 2025-02-01
### Added
- Two

## [1.0.0] - 2025-01-01
### Added
- One
";

        let mock_client = MockLlmClient::new(vec![TurnResponse {
            tool_calls: vec![],
            text: Some(updated_head.to_string()),
            stop_reason: StopReason::EndTurn,
            usage: fake_usage(),
        }]);

        let ctx = Context {
            repo_root: repo.path().to_path_buf(),
            repo: forge::Repo::github("test/repo"),
            tag: "v4.0.0".into(),
            target_commit: "v4.0.0".into(),
            prev_tag: "v3.0.0".into(),
            sources: vec![Source::Api(Box::new(mock_client))],
            workflow: Default::default(),
            rules: Default::default(),
            defaults: Defaults::default(),
            system_extra: None,
            context: None,
            forge_client: None,
        };

        let parsed = ParsedOutput {
            changelog: "### Added\n- New feature".into(),
            release_title: "v4.0.0".into(),
            release_body: "Body.".into(),
            review: crate::workflow::Review::default(),
            usage: Usage::default(),
        };

        let job = Arc::new(ProgressJobBuilder::new().build());
        update_changelog(&ctx, &parsed, false, &job).await.unwrap();

        let result = std::fs::read_to_string(repo.path().join("CHANGELOG.md")).unwrap();
        // Should contain the new version from LLM
        assert!(result.contains("[4.0.0]"));
        assert!(result.contains("New feature"));
        // Should preserve the tail (0.9.0)
        assert!(result.contains("[0.9.0]"));
        assert!(result.contains("Zero nine"));
        assert!(result.contains("- One\n\n## [0.9.0]"));
    }

    #[tokio::test]
    async fn test_update_changelog_repairs_existing_joined_boundaries() {
        let repo = TempRepo::new();
        repo.write_file(
            "CHANGELOG.md",
            "# Changelog\n\n## [Unreleased]\n\n## [1.0.0]\n## Fixed\n- Existing ([#1](https://github.com/jdx/communique/pull/1))## [0.9.0]\n## Fixed\n- Old\n",
        );
        repo.commit("initial");
        repo.tag("v1.0.0");
        repo.write_file("src/main.rs", "fn main() {}");
        repo.commit("fix: new fix");
        repo.tag("v1.1.0");

        let updated_head = "\
# Changelog

## [Unreleased]

## [1.1.0]
## Fixed
- New fix

## [1.0.0]
## Fixed
- Existing ([#1](https://github.com/jdx/communique/pull/1))

## [0.9.0]
## Fixed
- Old
";

        let mock_client = MockLlmClient::new(vec![TurnResponse {
            tool_calls: vec![],
            text: Some(updated_head.to_string()),
            stop_reason: StopReason::EndTurn,
            usage: fake_usage(),
        }]);

        let ctx = Context {
            repo_root: repo.path().to_path_buf(),
            repo: forge::Repo::github("test/repo"),
            tag: "v1.1.0".into(),
            target_commit: "v1.1.0".into(),
            prev_tag: "v1.0.0".into(),
            sources: vec![Source::Api(Box::new(mock_client))],
            workflow: Default::default(),
            rules: Default::default(),
            defaults: Defaults::default(),
            system_extra: None,
            context: None,
            forge_client: None,
        };

        let parsed = ParsedOutput {
            changelog: "## Fixed\n- New fix".into(),
            release_title: "v1.1.0".into(),
            release_body: "Body.".into(),
            review: crate::workflow::Review::default(),
            usage: Usage::default(),
        };

        let job = Arc::new(ProgressJobBuilder::new().build());
        update_changelog(&ctx, &parsed, false, &job).await.unwrap();

        let result = std::fs::read_to_string(repo.path().join("CHANGELOG.md")).unwrap();
        assert!(result.contains("pull/1))\n\n## [0.9.0]"));
        assert!(!result.contains(")## ["));
    }

    #[tokio::test]
    async fn test_update_changelog_moves_target_version_after_unreleased() {
        let repo = TempRepo::new();
        repo.write_file(
            "CHANGELOG.md",
            "# Changelog\n\n## [Unreleased]\n\n## [1.1.1]\n- Previous\n\n## [1.1.0]\n- Older\n",
        );
        repo.commit("initial");
        repo.tag("v1.1.1");
        repo.write_file("src/main.rs", "fn main() {}");
        repo.commit("fix: new fix");
        repo.tag("v1.1.2");

        let ctx = test_context(repo.path().to_path_buf(), "v1.1.2", "v1.1.1");
        let parsed = test_parsed_output("- New fix");

        let job = Arc::new(ProgressJobBuilder::new().build());
        update_changelog(&ctx, &parsed, false, &job).await.unwrap();

        let result = std::fs::read_to_string(repo.path().join("CHANGELOG.md")).unwrap();
        let v112 = result.find("## [1.1.2]").unwrap();
        let v111 = result.find("## [1.1.1]").unwrap();
        let v110 = result.find("## [1.1.0]").unwrap();
        assert!(v112 < v111);
        assert!(v111 < v110);
    }

    #[tokio::test]
    async fn test_update_changelog_errors_without_unreleased_header() {
        let repo = TempRepo::new();
        repo.write_file(
            "CHANGELOG.md",
            "# Changelog\n\n## [1.1.1]\n- Previous\n\n## [1.1.0]\n- Older\n",
        );
        repo.commit("initial");
        repo.tag("v1.1.1");
        repo.write_file("src/main.rs", "fn main() {}");
        repo.commit("fix: new fix");
        repo.tag("v1.1.2");

        let ctx = test_context(repo.path().to_path_buf(), "v1.1.2", "v1.1.1");
        let parsed = test_parsed_output("- New fix");
        let job = Arc::new(ProgressJobBuilder::new().build());

        let err = update_changelog(&ctx, &parsed, false, &job)
            .await
            .unwrap_err()
            .to_string();

        assert!(err.contains("does not contain ## [Unreleased] or ## Unreleased"));
        let result = std::fs::read_to_string(repo.path().join("CHANGELOG.md")).unwrap();
        assert!(result.starts_with("# Changelog\n\n## [1.1.1]"));
    }

    #[tokio::test]
    async fn test_update_changelog_dry_run_validates_duplicate_unreleased() {
        let repo = TempRepo::new();
        repo.write_file(
            "CHANGELOG.md",
            "# Changelog\n\n## [Unreleased]\n\n## [Unreleased]\n",
        );
        repo.commit("initial");
        repo.tag("v0.9.0");
        repo.write_file("src/main.rs", "fn main() {}");
        repo.commit("fix: new fix");
        repo.tag("v1.0.0");

        let ctx = test_context(repo.path().to_path_buf(), "v1.0.0", "v0.9.0");
        let parsed = test_parsed_output("- New fix");
        let job = Arc::new(ProgressJobBuilder::new().build());

        let err = update_changelog(&ctx, &parsed, true, &job)
            .await
            .unwrap_err()
            .to_string();

        assert!(err.contains("multiple Unreleased sections"));
    }

    #[test]
    fn test_format_version_header_matches_existing_styles() {
        assert_eq!(
            format_version_header(
                "# Changelog\n\n## [1.0.0](https://example.com) - 2025-01-01\n",
                "v1.1.0",
                "2025-02-01",
                "https://github.com/test/repo/releases/tag/v1.1.0",
            ),
            "## [1.1.0](https://github.com/test/repo/releases/tag/v1.1.0) - 2025-02-01"
        );
        assert_eq!(
            format_version_header(
                "# Changelog\n\n## v1.0.0 - 2025-01-01\n",
                "1.1.0",
                "2025-02-01",
                "https://github.com/test/repo/releases/tag/v1.1.0",
            ),
            "## v1.1.0 - 2025-02-01"
        );
        assert_eq!(
            format_version_header(
                "# Changelog\n\n## [1.0.0]\n",
                "1.1.0",
                "2025-02-01",
                "https://github.com/test/repo/releases/tag/v1.1.0",
            ),
            "## [1.1.0]"
        );
    }

    #[test]
    fn test_today() {
        let date = today();
        // Should be YYYY-MM-DD format
        assert_eq!(date.len(), 10);
        assert_eq!(date.as_bytes()[4], b'-');
        assert_eq!(date.as_bytes()[7], b'-');
    }
}
