mod agent;
mod changelog;
mod claude;
mod cli;
mod config;
mod error;
mod forge;
mod generate;
mod git;
mod github;
mod gitlab;
mod links;
mod llm;
mod output;
mod prompt;
mod providers;
mod release;
mod retry;
mod review;
mod tools;
mod usage;
mod workflow;

#[cfg(all(test, unix))]
mod stand_in;
#[cfg(test)]
mod test_helpers;

use std::process::ExitCode;
use std::time::Duration;

use jdx_err::{Mode, PanicHook, Renderer};
use log::LevelFilter;

use cli::{Cli, Command};
use config::Config;

#[tokio::main]
async fn main() -> ExitCode {
    PanicHook::new()
        .app("communique", env!("CARGO_PKG_VERSION"))
        .issues_url("https://github.com/jdx/communique/issues")
        .install();

    let cli = Cli::parse();

    if cli.quiet {
        // SAFETY: called before spawning any threads (pre-tokio runtime work)
        unsafe { std::env::set_var("CLX_NO_PROGRESS", "1") };
    }

    let level = if let Ok(rust_log) = std::env::var("RUST_LOG") {
        rust_log.parse().unwrap_or(LevelFilter::Info)
    } else if cli.verbose {
        LevelFilter::Debug
    } else {
        LevelFilter::Warn
    };
    let _ = clx::progress::ProgressLogger::new(level).init();

    clx::progress::set_interval(Duration::from_millis(100));
    if !console::user_attended_stderr() {
        clx::progress::set_output(clx::progress::ProgressOutput::Text);
    }

    let result = match cli.command {
        Command::Completion { shell } => match usage_rs::complete::Shell::from_name(&shell) {
            Some(shell) => {
                print!("{}", Cli::completion_script(shell));
                Ok(())
            }
            None => Err(jdx_err::err!("unsupported shell: {shell}")),
        },
        Command::Usage(usage) => usage.run(),
        Command::McpRelay => claude::relay(),
        Command::Sponsors => sponsors(),
        Command::Publish { draft, dry_run } => {
            workflow::publish_draft(&draft, dry_run, cli.config.as_deref()).await
        }
        Command::Init(init_args) => init(init_args.force),
        Command::Changelog(args) => changelog(args.command, cli.config.as_deref()),
        Command::Release(args) => release(args.command, cli.config.as_deref()).await,
        Command::Review(args) => {
            review::run(review::Options {
                commit: args.commit,
                base: args.base,
                repo: args.repo,
                output: args.output,
                site: args.site,
                model: args.model,
                claude: args.claude,
                max_cost: args.max_cost,
                base_url: args.base_url,
                dry_run: args.dry_run,
                config: cli.config,
            })
            .await
        }
        Command::Generate(g) => {
            generate::run(generate::GenerateOptions {
                tag: g.tag,
                workflow: g.workflow,
                prev_tag: g.prev_tag,
                github_release: g.github_release,
                gitlab_release: g.gitlab_release,
                changelog: g.changelog,
                concise: g.concise,
                dry_run: g.dry_run,
                repo: g.repo,
                model: g.model,
                max_tokens: g.max_tokens,
                claude: g.claude,
                provider: g.provider,
                base_url: g.base_url,
                headers: g.headers,
                openai_api: g.openai_api,
                openai_reasoning: g.openai_reasoning,
                output: g.output,
                config: cli.config,
            })
            .await
        }
    };

    clx::progress::flush();
    Renderer::new()
        .mode(if cli.verbose {
            Mode::Verbose
        } else {
            Mode::Friendly
        })
        .handle_exit(result)
}

async fn release(
    command: cli::ReleaseCommand,
    config: Option<&std::path::Path>,
) -> jdx_err::Result<()> {
    use jdx_err::IntoDiagnostic;

    let (outcome, json) = match command {
        cli::ReleaseCommand::Plan(args) => {
            release::print_plan(config, args.version.as_deref(), args.json).into_diagnostic()?;
            return Ok(());
        }
        cli::ReleaseCommand::Compare(args) => {
            release::print_comparison(config, &args.version, args.repo, args.json)
                .await
                .into_diagnostic()?;
            return Ok(());
        }
        cli::ReleaseCommand::Start(args) => {
            let ctx = release::Context::load(config, args.repo, true)
                .await
                .into_diagnostic()?;
            let options = release::StartOptions {
                version_command: args.version_command,
                replace: args.replace,
                if_due: args.if_due,
                dry_run: args.dry_run,
            };
            (release::start(&ctx, &options).await?, args.json)
        }
        cli::ReleaseCommand::Stage(args) => {
            let access = release::Access::load(config, args.repo, false).into_diagnostic()?;
            // A dry run comes before signing, when there is no packslip yet.
            let packslip = if args.dry_run && !args.no_packslip {
                args.packslip
            } else {
                release::list_option("packslip", args.packslip, args.no_packslip)?
            };
            let options = release::StageOptions {
                release: args.release,
                commit: args.commit,
                dir: args.dir,
                files: args.files,
                packslip,
                signer: args.signer,
                title: args.title,
                notes_file: args.notes_file,
                dry_run: args.dry_run,
            };
            (release::stage(&access, &options).await?, args.json)
        }
        cli::ReleaseCommand::Publish(args) => {
            let access = release::Access::load(config, args.repo, false).into_diagnostic()?;
            let options = release::PublishOptions {
                release: args.release,
                commit: args.commit,
                crates: release::list_option("crates", args.crates, args.no_crates)?,
                files: release::list_option("files", args.files, args.no_files)?,
                signer: args.signer,
                title: args.title,
                notes_file: args.notes_file,
                dry_run: args.dry_run,
            };
            (release::publish(&access, &options).await?, args.json)
        }
        cli::ReleaseCommand::Finish(args) => {
            let ctx = release::Context::load(config, args.repo, false)
                .await
                .into_diagnostic()?;
            let options = release::FinishOptions {
                version: args.version,
                tested_commit: args.tested_commit,
                wait: args
                    .wait
                    .then(|| std::time::Duration::from_secs(args.wait_minutes.saturating_mul(60))),
                dry_run: args.dry_run,
            };
            (release::finish(&ctx, &options).await?, args.json)
        }
        cli::ReleaseCommand::Sign(args) => {
            let options = release::SignOptions {
                archives: args.archives,
                bins: args.bin,
                identity: args.identity,
                identifier: args.identifier,
                entitlements: args.entitlements,
                notarize: !args.no_notarize,
                timeout: args.timeout,
            };
            return Ok(release::sign(&options).await?.print(args.json)?);
        }
    };
    Ok(outcome.print(json)?)
}

fn changelog(
    command: cli::ChangelogCommand,
    config: Option<&std::path::Path>,
) -> jdx_err::Result<()> {
    match command {
        cli::ChangelogCommand::Check(args) => {
            let event = std::env::var_os("GITHUB_EVENT_PATH")
                .filter(|path| !path.is_empty())
                .map(Into::into);
            let mut report =
                changelog::run_check(&git::repo_root()?, args.description, args.title, event)?;
            if args.warn_only {
                report.only_warn();
            }
            report.print(args.json)?;
            if report.status == changelog::Status::Failed {
                return Err(jdx_err::err!("the changelog check failed"));
            }
        }
        cli::ChangelogCommand::Preview(args) => {
            let root = git::repo_root()?;
            let repo = changelog_repo(&root, config)?;
            let preview = changelog::preview(&root, args.to.as_deref(), args.from.as_deref())?;
            preview.print(repo.as_ref(), args.explain, args.json)?;
        }
        cli::ChangelogCommand::Write(args) => {
            let root = git::repo_root()?;
            let repo = changelog_repo(&root, config)?;
            let from = args.from.as_deref();
            let written = changelog::write(&root, &args.version, from, repo.as_ref())?;
            print!("{}", written.section);
            let version = written.version;
            let Some(preview) = written.preview else {
                eprintln!("CHANGELOG.md has {version} already, so nothing changed");
                return Ok(());
            };
            for note in preview.notes(false) {
                eprintln!("{note}");
            }
            for path in written.deleted {
                eprintln!("Deleted {path}");
            }
            eprintln!("Wrote {version} to CHANGELOG.md");
        }
        cli::ChangelogCommand::Edit(args) => {
            let edit = changelog::edit(&git::repo_root()?, &args.number)?;
            if let Some(warning) = edit.warning {
                eprintln!("warning: {warning}");
            }
            let did = if edit.existed {
                "Already there:"
            } else {
                "Wrote"
            };
            eprintln!("{did} {}", edit.path);
        }
        cli::ChangelogCommand::Guide => print!("{}", changelog::guide()),
    }
    Ok(())
}

/// The repository that the changelog links to. Without one on a forge, it has no links.
fn changelog_repo(
    root: &std::path::Path,
    config: Option<&std::path::Path>,
) -> jdx_err::Result<Option<forge::Repo>> {
    use jdx_err::IntoDiagnostic;

    let config = match config {
        Some(path) => Config::load_from(path).into_diagnostic()?,
        None => Config::load(root).into_diagnostic()?,
    };
    let defaults = config.and_then(|c| c.defaults).unwrap_or_default();
    let settings = forge::RepoSettings {
        repo: defaults.repo,
        forge: defaults.forge,
        forge_url: defaults.forge_url,
        remote_url: git::remote_url(root),
    };
    Ok(forge::resolve_repo(settings, |name| std::env::var(name).ok()).ok())
}

fn init(force: bool) -> jdx_err::Result<()> {
    let repo_root = git::repo_root()?;
    let path = repo_root.join("communique.toml");

    if path.exists() && !force {
        return Err(error::Error::Config(format!(
            "{} already exists (use --force to overwrite)",
            path.display()
        ))
        .into());
    }

    xx::file::write(&path, Config::template())?;
    eprintln!("Wrote {}", path.display());
    Ok(())
}

fn sponsors() -> jdx_err::Result<()> {
    println!(
        "communique and the jdx.dev open source tools are sponsored by:\n\n  entire.io - https://entire.io\n  Omacom Foundation - https://omarchy.org/patrons/\n\nView all sponsors: https://jdx.dev/sponsors.html"
    );
    Ok(())
}
