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
mod tools;
mod usage;
mod workflow;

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
        Command::Changelog(args) => changelog(args.command),
        Command::Release(args) => release(args.command, cli.config.as_deref()).await,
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
                dry_run: args.dry_run,
            };
            (release::finish(&ctx, &options).await?, args.json)
        }
    };
    Ok(outcome.print(json)?)
}

fn changelog(command: cli::ChangelogCommand) -> jdx_err::Result<()> {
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
        cli::ChangelogCommand::Guide => print!("{}", changelog::guide()),
    }
    Ok(())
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
