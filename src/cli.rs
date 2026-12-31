use std::path::PathBuf;

use usage_rs::{Args, Cli, Subcommands};

use crate::providers::Provider;
use crate::providers::openai::{OpenAiApi, OpenAiReasoning};
use crate::usage;

/// Generate release notes for a git tag
#[derive(Debug, Args)]
#[usage(effect = "read")]
pub struct Generate {
    /// Git tag to generate release notes for
    #[usage(arg)]
    pub tag: String,

    #[usage(flatten)]
    pub workflow: crate::workflow::WorkflowOptions,

    /// Previous tag (auto-detected if omitted)
    #[usage(arg)]
    pub prev_tag: Option<String>,

    /// Push editorialized notes to the GitHub release
    #[usage(long, effect = "write", conflicts = "--draft")]
    pub github_release: bool,

    /// Create or update the GitLab release with the editorialized notes
    #[usage(long, effect = "write", conflicts = "--draft")]
    pub gitlab_release: bool,

    /// Update CHANGELOG.md with the generated changelog entry
    #[usage(long, effect = "write")]
    pub changelog: bool,

    /// Output concise changelog entry instead of detailed notes
    #[usage(long)]
    pub concise: bool,

    /// Generate notes without updating the release or verifying links
    #[usage(long, short = 'n')]
    pub dry_run: bool,

    /// Repository: GitHub owner/repo, or a GitLab group/subgroup/project path when `forge = "gitlab"` is set in communique.toml (auto-detected from git remote)
    #[usage(long)]
    pub repo: Option<String>,

    /// LLM model to use
    #[usage(long)]
    pub model: Option<String>,

    /// Max response tokens
    #[usage(long)]
    pub max_tokens: Option<u32>,

    /// How to pay for Claude models: api, subscription (the `claude` program), or both separated by a comma, where the second takes over at a usage limit
    #[usage(long, env = "COMMUNIQUE_CLAUDE")]
    pub claude: Option<crate::claude::BillingOrder>,

    /// LLM provider (anthropic or openai, auto-detected from model if omitted)
    #[usage(long)]
    pub provider: Option<Provider>,

    /// Base URL for the LLM API
    #[usage(long)]
    pub base_url: Option<String>,

    /// Custom OpenAI-compatible HTTP header (name: value); repeat to add more
    #[usage(long = "header")]
    pub headers: Vec<String>,

    /// OpenAI API to call: auto uses Responses for api.openai.com and Chat Completions for custom base URLs
    #[usage(long, choices("auto", "chat-completions", "responses"))]
    pub openai_api: Option<OpenAiApi>,

    /// Treat the OpenAI model as a reasoning model: auto detects gpt-5+ and o-series names
    #[usage(long, choices("auto", "always", "never"))]
    pub openai_reasoning: Option<OpenAiReasoning>,

    /// Write output to a file instead of stdout
    #[usage(long, short, effect = "write")]
    pub output: Option<PathBuf>,
}

/// Look for obvious malware in everything that changed since the last release
///
/// A smoke test before a release, not a security audit. Claude reads the changes as text, in
/// parts, and never runs them. The report names what wasn't read. Findings are only written
/// to the report, and the terminal just says that the review is done. Needs a clone with the full history.
#[derive(Debug, Args)]
#[usage(effect = "write")]
pub struct Review {
    /// Commit to review, as a hash or another git reference (default: HEAD)
    #[usage(arg)]
    pub commit: Option<String>,

    /// Where the review starts, as a commit or tag (default: the newest published GitHub release)
    #[usage(long)]
    pub base: Option<String>,

    /// File for the report: Markdown if its name ends in .md, otherwise JSON
    #[usage(long, short)]
    pub output: Option<PathBuf>,

    /// Send the report to the release site at this address. Works in GitHub Actions jobs with `id-token: write`
    #[usage(long)]
    pub site: Option<String>,

    /// Show what would be read and about what it would cost, without calling a model
    #[usage(long, short = 'n')]
    pub dry_run: bool,

    /// GitHub repository, as owner/repo (auto-detected from git remote)
    #[usage(long)]
    pub repo: Option<String>,

    /// Claude model to use (default: claude-opus-5-6)
    #[usage(long)]
    pub model: Option<String>,

    /// How to pay: api, subscription (the `claude` program), or both separated by a comma, where the second takes over at a usage limit
    #[usage(long, env = "COMMUNIQUE_CLAUDE")]
    pub claude: Option<crate::claude::BillingOrder>,

    /// Stop before the review costs more than this many dollars at API prices (default: 10)
    #[usage(long)]
    pub max_cost: Option<f64>,

    /// Base URL for the Claude API
    #[usage(long)]
    pub base_url: Option<String>,
}

/// Generate a communique.toml config file in the repo root
#[derive(Debug, Args)]
#[usage(effect = "write")]
pub struct Init {
    /// Overwrite existing config file
    #[usage(long, effect = "destructive")]
    pub force: bool,
}

/// Work with changelog entries in pull request descriptions
///
/// None of the commands calls a model or needs a token.
#[derive(Debug, Args)]
pub struct Changelog {
    #[usage(subcommand)]
    pub command: ChangelogCommand,
}

#[derive(Debug, Subcommands)]
pub enum ChangelogCommand {
    Check(Box<ChangelogCheck>),
    Preview(ChangelogPreview),
    Write(ChangelogWrite),
    Edit(ChangelogEdit),
    /// Explain how to write a pull request description with changelog entries
    #[usage(effect = "read")]
    Guide,
}

/// Check the `## Changelog` section of a pull request description
///
/// Needs a clone with the full history. In GitHub Actions it reads the pull
/// request from the event, so nothing has to be passed.
#[derive(Debug, Args)]
#[usage(effect = "read")]
pub struct ChangelogCheck {
    /// File with the description, or - for standard input (default: the pull request of the GitHub Actions run)
    #[usage(arg)]
    pub description: Option<PathBuf>,

    /// Title of the pull request. Without it, only the section itself is checked
    #[usage(long)]
    pub title: Option<String>,

    /// Show the problems without failing
    #[usage(long)]
    pub warn_only: bool,

    /// Print the result as JSON
    #[usage(long)]
    pub json: bool,
}

/// Correct the entries of a merged pull request
///
/// Creates changes/NUMBER.md with its present entries, or with its title if it has none.
/// Edit and commit that file. It counts instead of the description until the next
/// release. A file that exists already stays as it is.
#[derive(Debug, Args)]
#[usage(effect = "write")]
pub struct ChangelogEdit {
    /// Number of the pull request
    #[usage(arg)]
    pub number: String,
}

/// Show what the changelog of the next release says
///
/// Collects the entries from the commit messages since the last release and from the
/// files in changes/. A change without an entry is listed with its title. Changes no file, and needs a clone with
/// the full history.
#[derive(Debug, Args)]
#[usage(effect = "read")]
pub struct ChangelogPreview {
    /// Release to show instead of the next one, as a tag or another git reference (default: HEAD)
    #[usage(arg)]
    pub to: Option<String>,

    /// Release before it, as a tag or another git reference (default: the last one that it contains)
    #[usage(long)]
    pub from: Option<String>,

    /// List the changes that are left out, and why
    #[usage(long)]
    pub explain: bool,

    /// Print the result as JSON
    #[usage(long)]
    pub json: bool,
}

/// Write the section of a new release into CHANGELOG.md
///
/// Puts what `changelog preview` shows below an [Unreleased] section, or at the top, and
/// deletes the files in changes/ that it used. Commits nothing. Prints the section, also if the
/// changelog has it already. Then nothing changes.
#[derive(Debug, Args)]
#[usage(effect = "write")]
pub struct ChangelogWrite {
    /// Version of the release such as 1.2.3, or its tag. A version gets the same prefix as the last tag, or v
    #[usage(arg)]
    pub version: String,

    /// Release before it, as a tag or another git reference (default: the last one that HEAD contains)
    #[usage(long)]
    pub from: Option<String>,
}

/// Make a release on its own branch and merge it back afterwards
///
/// None of the commands calls a model. `start` and `finish` need GITHUB_TOKEN and only support GitHub.
#[derive(Debug, Args)]
pub struct Release {
    #[usage(subcommand)]
    pub command: ReleaseCommand,
}

#[derive(Debug, Subcommands)]
pub enum ReleaseCommand {
    Start(Box<ReleaseStart>),
    Stage(Box<ReleaseStage>),
    Publish(Box<ReleasePublish>),
    Finish(Box<ReleaseFinish>),
    Plan(Box<ReleasePlan>),
    Compare(Box<ReleaseCompare>),
    Sign(Box<ReleaseSign>),
}

/// Start a release: push its branch and open the pull request
///
/// Takes the newest commit of the base branch that passed its checks, runs the
/// repository's version command on it, and adds one commit with the result.
/// Later merges don't change the branch. Running it again changes nothing,
/// unless a check of the unpublished release failed and a newer commit passed.
#[derive(Debug, Args)]
#[usage(effect = "write")]
pub struct ReleaseStart {
    /// Shell command that updates the version and changelog, instead of release.version or release.version_command in communique.toml
    #[usage(long)]
    pub version_command: Option<String>,

    /// Replace an unpublished release even if none of its checks failed
    #[usage(long, effect = "destructive")]
    pub replace: bool,

    /// Do nothing unless a release is due, by release.every and release.types in communique.toml
    #[usage(long)]
    pub if_due: bool,

    /// Run the version command and show the result without pushing anything
    #[usage(long, short = 'n')]
    pub dry_run: bool,

    /// Print the result as JSON
    #[usage(long)]
    pub json: bool,

    /// GitHub owner/repo (auto-detected from git remote)
    #[usage(long)]
    pub repo: Option<String>,
}

/// Fill the draft of a release on GitHub, without publishing anything
///
/// First checks that the release branch is still at the commit, that the folder
/// has exactly the listed files, and that the packslip is signed. Then it makes
/// a new draft, uploads the files, and compares GitHub's checksums with the
/// list. An older draft of the same release is deleted.
#[derive(Debug, Args)]
#[usage(effect = "destructive")]
pub struct ReleaseStage {
    /// Version, tag or release branch, such as release/1.2.3
    #[usage(arg)]
    pub release: String,

    /// Full hash of the tested commit
    #[usage(long)]
    pub commit: String,

    /// Folder with the files of the release and nothing else
    #[usage(long)]
    pub dir: PathBuf,

    /// List of these files in the format of `sha256sum`, from the job that made them
    #[usage(long)]
    pub files: PathBuf,

    /// Signed packslip of the release, not in the folder or the list
    #[usage(long)]
    pub packslip: Option<PathBuf>,

    /// Make the draft without a packslip
    #[usage(long)]
    pub no_packslip: bool,

    /// Workflow that must have signed the packslip, such as .github/workflows/release.yml@refs/heads/main
    #[usage(long)]
    pub signer: Option<String>,

    /// Title of the release (default: the tag)
    #[usage(long)]
    pub title: Option<String>,

    /// File with the release notes; without it, release publish needs them
    #[usage(long)]
    pub notes_file: Option<PathBuf>,

    /// Check everything without touching the draft; works without a packslip too
    #[usage(long, short = 'n')]
    pub dry_run: bool,

    /// Print the result as JSON, with the list of all files in the draft
    #[usage(long)]
    pub json: bool,

    /// GitHub owner/repo (auto-detected from git remote)
    #[usage(long)]
    pub repo: Option<String>,
}

/// Publish the crates of a release, then its draft on GitHub
///
/// First checks that the release branch is still at the commit, that the draft
/// has exactly the expected files, and that its packslip is signed. Then it
/// publishes the crates without compiling them, and makes the draft public,
/// which makes the tag. Running it again continues where it stopped.
#[derive(Debug, Args)]
#[usage(effect = "write")]
pub struct ReleasePublish {
    /// Version, tag or release branch, such as release/1.2.3
    #[usage(arg)]
    pub release: String,

    /// Full hash of the tested commit, which gets the tag
    #[usage(long)]
    pub commit: String,

    /// Crates to publish: a file with the output of `sha256sum -- *.crate` from the job that compiled them
    #[usage(long)]
    pub crates: Option<PathBuf>,

    /// Publish no crate
    #[usage(long)]
    pub no_crates: bool,

    /// Files that the draft must have: a list in the format of `sha256sum`
    #[usage(long)]
    pub files: Option<PathBuf>,

    /// The release has no files
    #[usage(long)]
    pub no_files: bool,

    /// Workflow that must have signed the packslip, such as .github/workflows/release.yml@refs/heads/main
    #[usage(long)]
    pub signer: Option<String>,

    /// Title of the release (default: the one of the draft)
    #[usage(long)]
    pub title: Option<String>,

    /// File with the release notes (default: the ones of the draft)
    #[usage(long)]
    pub notes_file: Option<PathBuf>,

    /// Check everything without publishing
    #[usage(long, short = 'n')]
    pub dry_run: bool,

    /// Print the result as JSON
    #[usage(long)]
    pub json: bool,

    /// GitHub owner/repo (auto-detected from git remote)
    #[usage(long)]
    pub repo: Option<String>,
}

/// Finish a published release: merge its pull request back with a merge commit
///
/// Checks that the release tag points to the release commit. On a conflict it
/// merges nothing and lists the files.
#[derive(Debug, Args)]
#[usage(effect = "write")]
pub struct ReleaseFinish {
    /// Version or tag (default: the published release that isn't merged back yet)
    #[usage(arg)]
    pub version: Option<String>,

    /// Full hash of the commit whose checks passed; refuse if the release branch is at another one
    #[usage(long)]
    pub tested_commit: Option<String>,

    /// Wait until the checks that the base branch requires have finished on the pull request
    #[usage(long)]
    pub wait: bool,

    /// Give up waiting after this many minutes
    #[usage(long, default = "30")]
    pub wait_minutes: u64,

    /// Check the release and look for conflicts without merging
    #[usage(long, short = 'n')]
    pub dry_run: bool,

    /// Print the result as JSON
    #[usage(long)]
    pub json: bool,

    /// GitHub owner/repo (auto-detected from git remote)
    #[usage(long)]
    pub repo: Option<String>,
}

/// Show what a release would build, contain and publish (not stable yet)
///
/// Reads [release] with `format = 0`, [build.*], [archive.*], [publish.*] and the
/// other release sections of communique.toml. It changes nothing and needs no
/// token. The settings and the output can still change in any version.
#[derive(Debug, Args)]
#[usage(effect = "read")]
pub struct ReleasePlan {
    /// Version or tag (default: the checked out release branch's, or the last tag's with -dev)
    #[usage(arg)]
    pub version: Option<String>,

    /// Print the plan as JSON; `matrix` in it is a matrix for GitHub Actions
    #[usage(long)]
    pub json: bool,
}

/// Compare the planned file names with those of an earlier release (not stable yet)
///
/// Only reads. GITHUB_TOKEN is optional for public repositories.
#[derive(Debug, Args)]
#[usage(effect = "read")]
pub struct ReleaseCompare {
    /// Version or tag of the earlier release
    #[usage(arg)]
    pub version: String,

    /// Print the result as JSON
    #[usage(long)]
    pub json: bool,

    /// GitHub owner/repo (auto-detected from git remote)
    #[usage(long)]
    pub repo: Option<String>,
}

/// Sign the macOS programs in finished archives and have Apple check them
///
/// Only works on a Mac. Replaces each archive with one where the named programs are
/// signed and nothing else is different. If anything fails, all archives stay as
/// they were.
///
/// The keys come from the environment: APPLE_CERTIFICATE (a .p12 file as base64),
/// APPLE_CERTIFICATE_PASSWORD, APPLE_NOTARY_KEY (a .p8 file, as text or base64),
/// APPLE_NOTARY_KEY_ID and APPLE_NOTARY_ISSUER.
#[derive(Debug, Args)]
#[usage(effect = "write")]
pub struct ReleaseSign {
    /// Archives to sign, .tar.gz or .tgz
    #[usage(arg)]
    pub archives: Vec<PathBuf>,

    /// Program to sign, by name or by its path in the archive (repeatable). Every archive must have it
    #[usage(long)]
    pub bin: Vec<String>,

    /// Name of the certificate, or its SHA-1 fingerprint
    #[usage(long)]
    pub identity: String,

    /// Name inside the signature, such as `com.example.{{ bin_name }}`
    #[usage(long)]
    pub identifier: String,

    /// Plist file with entitlements for the programs
    #[usage(long)]
    pub entitlements: Option<PathBuf>,

    /// Only sign, without Apple's check. macOS blocks such programs after a download with a browser
    #[usage(long)]
    pub no_notarize: bool,

    /// How long to wait for Apple's check, such as 45m
    #[usage(long, default = "30m")]
    pub timeout: String,

    /// Print the result as JSON
    #[usage(long)]
    pub json: bool,
}

#[derive(Subcommands)]
pub enum Command {
    /// Generate a self-contained shell completion script
    #[usage(effect = "read")]
    Completion {
        /// Shell: bash, zsh, fish, or powershell
        #[usage(arg)]
        shell: String,
    },
    /// Generate release notes for a git tag
    Generate(Box<Generate>),
    /// Publish an edited JSON draft without invoking an LLM
    #[usage(effect = "write")]
    Publish {
        /// JSON artifact written by generate --draft
        #[usage(arg)]
        draft: PathBuf,
        /// Preview the final release body without writing to GitHub or GitLab
        #[usage(long)]
        dry_run: bool,
    },
    /// Look for obvious malware in everything that changed since the last release
    Review(Box<Review>),
    /// Work with changelog entries in pull request descriptions
    Changelog(Box<Changelog>),
    /// Make a release on its own branch and merge it back afterwards
    Release(Box<Release>),
    /// Generate a communique.toml config file in the repo root
    Init(Box<Init>),
    /// Show the companies sponsoring communique and the jdx.dev open source tools
    #[usage(effect = "read")]
    Sponsors,
    #[usage(hide)]
    McpRelay,
    #[usage(hide)]
    Usage(Box<usage::Usage>),
}

/// Editorialized release notes powered by AI
#[derive(Cli)]
#[usage(completion = true)]
#[usage(
    name = "communique",
    bin = "communique",
    version,
    usage = "Usage: communique [OPTIONS] <COMMAND>",
    min_usage_version = "4.0",
    unknown_flags = "error"
)]
pub struct Cli {
    #[usage(subcommand)]
    pub command: Command,

    /// Enable verbose logging output
    #[usage(long, short, global)]
    pub verbose: bool,

    /// Suppress progress output
    #[usage(long, short, global)]
    pub quiet: bool,

    /// Path to config file (default: communique.toml in repo root)
    #[usage(long, short, global)]
    pub config: Option<PathBuf>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    #[test]
    fn workflow_flags_bind_and_drafts_cannot_publish_during_generation() {
        let parse = |args: &[&str]| {
            Cli::parse_from(&args.iter().map(OsStr::new).collect::<Vec<_>>())
                .map_err(|err| format!("{err:?}"))
        };
        let cli = parse(&[
            "generate",
            "v2.0.0",
            "--draft",
            "release.json",
            "--path",
            "cli",
            "--path",
            "shared",
            "--channel",
            "stable",
            "--header",
            "x-one: first",
            "--header",
            "x-two: second",
            "--openai-api",
            "chat-completions",
            "--openai-reasoning",
            "never",
        ])
        .unwrap();
        let Command::Generate(g) = cli.command else {
            panic!("expected generate")
        };
        assert_eq!(g.workflow.paths, ["cli", "shared"]);
        assert_eq!(g.headers, ["x-one: first", "x-two: second"]);
        assert_eq!(g.openai_api, Some(OpenAiApi::ChatCompletions));
        assert_eq!(g.openai_reasoning, Some(OpenAiReasoning::Never));
        assert!(matches!(
            g.workflow.channel,
            Some(crate::workflow::Channel::Stable)
        ));
        assert!(
            parse(&[
                "generate",
                "v2",
                "--draft",
                "release.json",
                "--github-release"
            ])
            .is_err()
        );
        assert!(parse(&["generate", "v2", "--channel", "unknown"]).is_err());
        assert!(parse(&["generate", "v2", "--openai-api", "completions"]).is_err());
        let cli = parse(&["publish", "release.json", "--dry-run"]).unwrap();
        assert!(matches!(
            cli.command,
            Command::Publish { dry_run: true, .. }
        ));
    }

    #[test]
    fn typed_commands_bind_their_fields() {
        let argv: &[&OsStr] = &[
            OsStr::new("--verbose"),
            OsStr::new("generate"),
            OsStr::new("v1.2.3"),
            OsStr::new("v1.2.2"),
            OsStr::new("--github-release"),
            OsStr::new("--max-tokens"),
            OsStr::new("2048"),
            OsStr::new("--provider"),
            OsStr::new("openai"),
        ];
        let cli = Cli::parse_from(argv).expect("generate should parse");
        assert!(cli.verbose);
        check_command(cli.command, "generate");

        for (argv, expected) in [
            (&[OsStr::new("init"), OsStr::new("--force")][..], "init"),
            (&[OsStr::new("sponsors")][..], "sponsors"),
            (&[OsStr::new("usage")][..], "usage"),
            (
                &[OsStr::new("completion"), OsStr::new("bash")][..],
                "completion",
            ),
        ] {
            let cli = Cli::parse_from(argv).expect("command should parse");
            check_command(cli.command, expected);
        }
    }

    /// A second command line merges into a parsed value rather than replacing it,
    /// which is what keeps globals set on the first line in force.
    #[test]
    fn a_later_command_line_merges_into_the_parsed_value() {
        let mut cli = Cli::parse_from(&[OsStr::new("--verbose"), OsStr::new("sponsors")])
            .expect("sponsors should parse");

        cli.try_update_from(&[
            OsStr::new("generate"),
            OsStr::new("v1.2.3"),
            OsStr::new("v1.2.2"),
            OsStr::new("--github-release"),
            OsStr::new("--max-tokens"),
            OsStr::new("2048"),
            OsStr::new("--provider"),
            OsStr::new("openai"),
        ])
        .expect("the second command line should merge");

        assert!(cli.verbose, "the standing global survives the merge");
        check_command(cli.command, "generate");
    }

    fn check_command(command: Command, expected: &str) {
        match command {
            Command::Generate(generate) => {
                assert_eq!(expected, "generate");
                assert_eq!(generate.tag, "v1.2.3");
                assert_eq!(generate.prev_tag.as_deref(), Some("v1.2.2"));
                assert!(generate.github_release);
                assert_eq!(generate.max_tokens, Some(2048));
                assert_eq!(generate.provider, Some(Provider::OpenAI));
            }
            Command::Init(init) => {
                assert_eq!(expected, "init");
                assert!(init.force);
            }
            Command::Publish { .. } => assert_eq!(expected, "publish"),
            Command::Review(_) => assert_eq!(expected, "review"),
            Command::Changelog(_) => assert_eq!(expected, "changelog"),
            Command::Release(_) => assert_eq!(expected, "release"),
            Command::Sponsors => assert_eq!(expected, "sponsors"),
            Command::McpRelay | Command::Usage(_) => assert_eq!(expected, "usage"),
            Command::Completion { shell } => {
                assert_eq!(expected, "completion");
                assert_eq!(shell, "bash");
            }
        }
    }
}
