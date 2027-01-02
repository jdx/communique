//! `communique review`: a smoke test for obvious malware in what changed since
//! the last release.
//!
//! The changes may come from an attacker. They are only handled as text, the
//! model has no tools, and settings come from where the review starts. Findings
//! only go into the report, never to the terminal, whose output is public in
//! many CI systems.

mod changes;
mod crates;
mod parts;
mod payment;
mod report;
mod site;
#[cfg(test)]
mod tests;
mod text;
mod verdict;

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use futures_util::{StreamExt, stream};
use serde::Deserialize;
use tokio::sync::Notify;

use crate::claude::BillingOrder;
use crate::error::{Error, Result};
use crate::forge::{self, ForgeKind};
use crate::github::GitHubClient;
use crate::llm::Question;
use changes::{Group, Material, Repo};
use crates::Package;
use parts::Part;
use payment::Payment;
use report::{Finding, Report, State};
use site::Site;
use verdict::Verdict;

const DEFAULT_MODEL: &str = "claude-opus-5-6";
const DEFAULT_MAX_COST: f64 = 10.0;
/// How much the model thinks before it answers.
const EFFORT: &str = "medium";
/// Parts that are read at the same time.
const AT_ONCE: usize = 4;

/// The section `[review]` of `communique.toml`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewConfig {
    model: Option<String>,
    claude: Option<BillingOrder>,
    max_cost: Option<f64>,
}

impl ReviewConfig {
    pub fn validate(&self) -> Result<()> {
        if let Some(cost) = self.max_cost
            && !(cost.is_finite() && cost > 0.0)
        {
            return Err(Error::Config("max_cost must be greater than 0".into()));
        }
        if let Some(model) = &self.model
            && !model.starts_with("claude-")
        {
            return Err(Error::Config(format!(
                "the review needs a Claude model, such as {DEFAULT_MODEL}, not '{model}'"
            )));
        }
        Ok(())
    }

    fn model(&self) -> &str {
        self.model.as_deref().unwrap_or(DEFAULT_MODEL)
    }

    /// Reads the settings of the review, and nothing else, from a whole file.
    fn read(text: &str) -> Result<Self> {
        #[derive(Default, Deserialize)]
        #[serde(default)]
        struct Defaults {
            claude: Option<BillingOrder>,
        }
        #[derive(Deserialize)]
        struct File {
            #[serde(default)]
            defaults: Defaults,
            #[serde(default)]
            review: ReviewConfig,
        }
        let file: File = toml::from_str(text)
            .map_err(|e| Error::Config(format!("communique.toml: {}", e.message())))?;
        Ok(Self {
            claude: file.review.claude.or(file.defaults.claude),
            ..file.review
        })
    }
}

pub struct Options {
    pub commit: Option<String>,
    pub base: Option<String>,
    pub repo: Option<String>,
    pub output: Option<PathBuf>,
    pub site: Option<String>,
    pub model: Option<String>,
    pub claude: Option<BillingOrder>,
    pub max_cost: Option<f64>,
    pub base_url: Option<String>,
    pub dry_run: bool,
    pub config: Option<PathBuf>,
}

/// Where a review starts: a commit and what to call it.
struct Base {
    commit: String,
    name: String,
    /// Why somebody could have moved the tag since the release.
    movable: Option<&'static str>,
}

pub async fn run(options: Options) -> jdx_err::Result<()> {
    if options.output.is_none() && options.site.is_none() && !options.dry_run {
        return Err(jdx_err::err!(
            "pass --output FILE or --site ADDRESS for the report. Findings aren't shown in the \
             terminal"
        ));
    }
    if let Some(output) = options.output.as_ref().filter(|_| !options.dry_run) {
        // Before anything is paid for.
        Report::check_place(output)
            .map_err(|err| jdx_err::err!("can't write {}: {err}", output.display()))?;
    }
    let root = crate::git::repo_root()?;
    let repo = Repo::new(&root);
    let commit = repo.commit(options.commit.as_deref().unwrap_or("HEAD"))?;
    let lookup = |name: &str| std::env::var(name).ok();
    let site = options.site.as_deref();
    let site = site.map(|address| Site::new(address, lookup)).transpose()?;
    if options.dry_run {
        let (settings, material, _) =
            prepare(&options, &root, &repo, &commit, site.as_ref()).await?;
        println!("{}", plan(settings.model(), &material));
        return Ok(());
    }
    if let Some(site) = &site {
        site.running(&commit).await?;
    }
    let result = review_commit(&options, &root, &repo, &commit, site.as_ref()).await;
    let (report, failure) = match result {
        Ok(result) => result,
        Err(err) => {
            if let Some(site) = &site {
                let reason = format!("The review stopped: {err}");
                if let Err(err) = site.failed(&commit, &reason).await {
                    log::warn!("could not tell the release site that the review failed: {err}");
                }
            }
            return Err(err.into());
        }
    };
    // One of them can fail without the other, and the report is paid for.
    let save = |output: &PathBuf| {
        let err = report.save(output).err()?;
        Some(format!("could not write {}: {err}", output.display()))
    };
    let not_saved = options.output.as_ref().and_then(save);
    let sent = match &site {
        Some(site) => Some(site.send(&report).await),
        None => None,
    };
    let mut places = Vec::new();
    if let Some(output) = &options.output {
        places.push(format!("in {}", output.display()));
    }
    if site.is_some() {
        places.push("on the release site".into());
    }
    let places = places.join(" and ");
    let lost = [
        not_saved,
        sent.and_then(|sent| Some(sent.err()?.to_string())),
    ];
    let mut lost: Vec<String> = lost.into_iter().flatten().collect();
    if !lost.is_empty() {
        lost.extend(failure.map(|err| format!("the review stopped: {err}")));
        return Err(jdx_err::err!("{}", lost.join(". Also, ")));
    }
    match failure {
        None => {
            eprintln!("The review is done. The report is {places}");
            Ok(())
        }
        Some(err) => Err(jdx_err::err!(
            "the review stopped: {err}. What it has so far is {places}"
        )),
    }
}

/// Finds out where to start, and collects what to read.
async fn prepare(
    options: &Options,
    root: &Path,
    repo: &Repo,
    commit: &str,
    site: Option<&Site>,
) -> Result<(ReviewConfig, Material, Option<Base>)> {
    let release = match site {
        Some(site) => Some(site.release(commit).await?),
        None => None,
    };
    let base = match (&options.base, &release) {
        (None, Some(release)) => match &release.base {
            Some(base) => Some(Base {
                commit: repo.commit(&base.commit)?,
                name: text::name(&base.name),
                movable: (base.kind.as_deref() != Some("confirmed"))
                    .then_some("The release site doesn't say that this commit was confirmed"),
            }),
            None => None,
        },
        _ => find_base(options, root, repo, commit).await?,
    };
    match &base {
        Some(base) => eprintln!("Reviewing {} since {}", &commit[..12], base.name),
        None => eprintln!(
            "Reviewing all of {}, there is no release yet",
            &commit[..12]
        ),
    }
    let settings = settings(options, repo, base.as_ref())?;
    let start = base.as_ref().map(|base| &*base.commit);
    let mut material = repo.material(start, commit)?;
    // A package that is missing in an incomplete list doesn't have to be vetted.
    let unvetted = release.as_ref().filter(|release| release.complete);
    let unvetted = unvetted.map(|release| &release.packages);
    let url = crates::CRATES_IO;
    crates::add(&mut material, repo, start, commit, unvetted, url).await?;
    Ok((settings, material, base))
}

/// The report, with the error if the review stopped.
async fn review_commit(
    options: &Options,
    root: &Path,
    repo: &Repo,
    commit: &str,
    site: Option<&Site>,
) -> Result<(Report, Option<Error>)> {
    let (settings, material, base) = prepare(options, root, repo, commit, site).await?;
    let model = settings.model();
    let payment = Payment::new(
        model.into(),
        settings.claude.as_ref(),
        options.base_url.clone(),
    );
    let max_cost = settings.max_cost.unwrap_or(DEFAULT_MAX_COST);
    let (mut report, failure) = review(commit.into(), material, model, &payment, max_cost).await;
    if let Some(Base {
        commit,
        name,
        movable: Some(reason),
    }) = &base
    {
        report.summary.push_str(&format!(
            " It started at the tag {name}, which is on {}. {reason}, so somebody could have moved \
             its tag in order to hide changes.",
            &commit[..12]
        ));
    }
    Ok((report, failure))
}

/// A change could weaken its own review with other settings. So they come from
/// the commit where the review starts.
fn settings(options: &Options, repo: &Repo, base: Option<&Base>) -> Result<ReviewConfig> {
    let text = match (&options.config, base) {
        (Some(path), _) => Some(xx::file::read_to_string(path)?),
        (None, Some(base)) => repo.file(&base.commit, "communique.toml")?,
        (None, None) => None,
    };
    let from_file = text.as_deref().map(ReviewConfig::read).transpose()?;
    let from_file = from_file.unwrap_or_default();
    let settings = ReviewConfig {
        model: options.model.clone().or(from_file.model),
        claude: options.claude.clone().or(from_file.claude),
        max_cost: options.max_cost.or(from_file.max_cost),
    };
    settings.validate()?;
    Ok(settings)
}

async fn find_base(
    options: &Options,
    root: &Path,
    repo: &Repo,
    commit: &str,
) -> Result<Option<Base>> {
    if let Some(name) = &options.base {
        return Ok(Some(Base {
            commit: repo.commit(name)?,
            name: text::name(name),
            movable: None,
        }));
    }
    let forge = forge::resolve_repo(
        forge::RepoSettings {
            repo: options.repo.clone(),
            remote_url: crate::git::remote_url(root),
            ..Default::default()
        },
        |name| std::env::var(name).ok(),
    )?;
    if forge.kind != ForgeKind::GitHub {
        return Err(Error::Config(
            "the last release is only looked up on GitHub. Pass --base with its tag".into(),
        ));
    }
    let token = std::env::var("GITHUB_TOKEN").unwrap_or_default();
    let client = GitHubClient::new(token, &forge.path)?;
    newest_release(&client, repo, commit).await
}

/// The newest published release on another commit. A tag without a release
/// doesn't count: whoever can push could put one right behind a bad commit.
async fn newest_release(client: &GitHubClient, repo: &Repo, commit: &str) -> Result<Option<Base>> {
    let get = async |path: &str| {
        let (status, body) = client.request(reqwest::Method::GET, path, None).await?;
        if !status.is_success() {
            return Err(Error::GitHub(format!(
                "could not read the releases: {status}"
            )));
        }
        Ok(body)
    };
    // They come with the newest first. Later pages only matter if the first has
    // nothing but drafts and prereleases.
    for page in 1.. {
        let found = get(&format!("/releases?per_page=100&page={page}")).await?;
        let mut releases: Vec<PublishedRelease> = serde_json::from_value(found)?;
        if releases.is_empty() {
            break;
        }
        releases.retain(|release| !release.draft && !release.prerelease);
        releases.sort_by(|a, b| b.published_at.cmp(&a.published_at));
        for release in releases {
            let tag = forge::encode_path(&release.tag_name, false);
            let found = get(&format!("/commits/refs%2Ftags%2F{tag}")).await?;
            let found = found["sha"].as_str().unwrap_or_default();
            if found != commit {
                return Ok(Some(Base {
                    commit: repo.commit(found)?,
                    name: text::name(&release.tag_name),
                    movable: (!release.immutable).then_some("That release isn't immutable"),
                }));
            }
        }
    }
    Ok(None)
}

#[derive(Debug, Deserialize)]
struct PublishedRelease {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    published_at: Option<String>,
    #[serde(default)]
    immutable: bool,
}

/// What a dry run shows. Its log can be public, and the reason why something
/// can't be read can already be a finding. So it only gives the names.
fn plan(model: &str, material: &Material) -> String {
    let parts = parts::parts(&material.items);
    let overview = parts::overview(material);
    let cost: f64 = parts
        .iter()
        .map(|part| price(model, part, material, &overview).0)
        .sum();
    let mut plan = format!(
        "Would read {} files in {} parts with {model}, for about ${cost:.2} at API prices",
        material.items.len(),
        parts.len()
    );
    for unread in &material.unread {
        // The name can have parentheses too. The reason is in the last ones.
        let name = match unread.rsplit_once(" (") {
            Some((name, reason)) if reason.ends_with(')') => name,
            _ => unread,
        };
        plan.push_str(&format!("\nWould not read {name}"));
    }
    plan
}

fn price(model: &str, part: &Part<'_>, material: &Material, overview: &str) -> (f64, f64) {
    payment::estimate(model, part.len(&material.items, overview))
}

/// Why a part has no answer.
enum Skipped {
    /// The model gave none, for this reason.
    Unanswered(String),
    /// The limit for the cost would be passed.
    TooExpensive,
    /// An earlier part ended the review.
    Stopped,
}

/// The money for one review, which parts running at the same time share.
struct Budget {
    max: f64,
    spent: f64,
    /// The most that the running parts can cost.
    reserved: f64,
    running: usize,
}

/// Reads all parts. An error ends the review, but what is finished stays in the
/// report.
async fn review(
    commit: String,
    material: Material,
    model: &str,
    payment: &Payment,
    max_cost: f64,
) -> (Report, Option<Error>) {
    let parts = parts::parts(&material.items);
    let overview = parts::overview(&material);
    let budget = Mutex::new(Budget {
        max: max_cost,
        spent: 0.0,
        reserved: 0.0,
        running: 0,
    });
    let finished = Notify::new();
    let failure = Mutex::new(None);
    let ask = async |part: &Part<'_>| -> std::result::Result<parts::Outcome, Skipped> {
        let (_, most) = price(model, part, &material, &overview);
        loop {
            // Before the check, so that no part finishes unnoticed after it.
            let mut one_finished = std::pin::pin!(finished.notified());
            one_finished.as_mut().enable();
            {
                let mut budget = budget.lock().expect("no panics");
                if failure.lock().expect("no panics").is_some() {
                    return Err(Skipped::Stopped);
                }
                if budget.spent + most > budget.max {
                    return Err(Skipped::TooExpensive);
                }
                if budget.spent + budget.reserved + most <= budget.max {
                    budget.reserved += most;
                    budget.running += 1;
                    break;
                }
            }
            // The running parts usually cost less than they could.
            one_finished.await;
        }
        let answer = ask_part(part, &material, &overview, payment).await;
        // A waiting part only sees all of this together, also a failure.
        let mut budget = budget.lock().expect("no panics");
        budget.reserved -= most;
        budget.running -= 1;
        if budget.running == 0 {
            // Without what rounding leaves. A waiting part might not start then,
            // and nothing would wake it again.
            budget.reserved = 0.0;
        }
        finished.notify_waiters();
        match answer {
            Ok(answer) => {
                budget.spent += payment::cost(model, &answer.usage);
                let value = answer.value.map_err(Skipped::Unanswered)?;
                part.outcome(&material.items, value)
                    .map_err(|_| Skipped::Unanswered("the model gave no valid answer".into()))
            }
            Err(err) => {
                failure.lock().expect("no panics").get_or_insert(err);
                Err(Skipped::Stopped)
            }
        }
    };
    let outcomes: Vec<_> = stream::iter(&parts)
        .map(ask)
        .buffered(AT_ONCE)
        .collect()
        .await;

    let mut missing: Vec<Option<String>> = vec![None; material.items.len()];
    let mut findings: Vec<Finding> = material.findings.clone();
    let mut too_expensive = false;
    for (part, outcome) in parts.iter().zip(outcomes) {
        let (read, reason) = match outcome {
            Ok(outcome) => {
                findings.extend(outcome.findings);
                (
                    outcome.read,
                    "the model didn't say that it read it".to_string(),
                )
            }
            Err(Skipped::Unanswered(reason)) => (vec![], reason),
            Err(Skipped::Stopped) => (vec![], "the review stopped before".into()),
            Err(Skipped::TooExpensive) => {
                too_expensive = true;
                (vec![], "over the cost limit".into())
            }
        };
        for item in part.items().filter(|item| !read.contains(item)) {
            missing[item].get_or_insert(reason.clone());
        }
    }
    let Tally {
        files,
        read,
        unread,
        packages,
    } = Tally::new(&material, &missing);

    let failure = failure.into_inner().expect("no panics");
    let mut spent = budget.into_inner().expect("no panics").spent;
    let verdict = match &failure {
        None => {
            let left = max_cost - spent;
            let (verdict, cost) = ask_verdict(&findings, &unread, model, payment, left).await;
            spent += cost;
            verdict
        }
        // Whatever wasn't read could be the worst of it.
        Some(_) => None,
    };
    let mut summary = String::new();
    if let Some(err) = &failure {
        summary.push_str(&format!(
            "The review stopped: {}. ",
            text::name(&err.to_string())
        ));
    }
    if too_expensive {
        summary.push_str(&format!(
            "It reached its limit of ${max_cost:.2}, so not everything was read. "
        ));
    }
    summary.push_str(&format!(
        "Read {files} of {} changed files",
        material.names.len() - material.packages.len()
    ));
    if material.dependencies > 0 {
        summary.push_str(&format!(
            " and all of {} of {} new dependencies",
            packages.len(),
            material.dependencies
        ));
    }
    let used = payment.used();
    if !used.is_empty() {
        summary.push_str(&format!(
            " with {model}, paid with the {}. That is about ${spent:.2} at API prices",
            used.join(" and the ")
        ));
    }
    if material.vetted > 0 {
        summary.push_str(&format!(
            ". New dependencies that were vetted before and not read again: {}",
            material.vetted
        ));
    }
    summary.push_str(". This is a smoke test for obvious malware, not an audit.");
    let mut report = Report {
        kind: "review",
        commit,
        state: if failure.is_some() {
            State::Failed
        } else {
            State::Done
        },
        summary,
        verdict,
        findings,
        read,
        unread,
        packages,
    };
    report.tidy();
    (report, failure)
}

/// What was read in the end.
struct Tally {
    files: usize,
    read: Vec<String>,
    unread: Vec<String>,
    packages: Vec<Package>,
}

impl Tally {
    /// `missing` says for each item why it wasn't read.
    fn new(material: &Material, missing: &[Option<String>]) -> Self {
        let mut tally = Self {
            files: 0,
            read: Vec::new(),
            unread: Vec::new(),
            packages: Vec::new(),
        };
        for (item, missing) in material.items.iter().zip(missing) {
            match missing {
                // Dependencies are named as a whole.
                None if item.group == Group::Package => {}
                None => {
                    tally.files += 1;
                    tally.read.push(item.name.clone());
                }
                Some(reason) => tally.unread.push(format!("{} ({reason})", item.name)),
            }
        }
        for reading in &material.packages {
            let complete = missing[reading.items.clone()].iter().all(Option::is_none);
            if complete && !reading.incomplete {
                tally.read.push(reading.name.clone());
                tally.packages.push(reading.package.clone());
            }
        }
        tally.unread.extend(material.unread.iter().cloned());
        tally
    }
}

/// The light for the whole release, and what it cost. The review is done
/// without one too, so an error isn't a reason to lose its report.
async fn ask_verdict(
    findings: &[Finding],
    unread: &[String],
    model: &str,
    payment: &Payment,
    left: f64,
) -> (Option<Verdict>, f64) {
    let none = |reason: &str| log::warn!("the review has no verdict: {reason}");
    let text = match marker() {
        Ok(marker) => verdict::question(findings, unread, &marker),
        Err(err) => {
            none(&err.to_string());
            return (None, 0.0);
        }
    };
    let (_, most) = payment::estimate(model, verdict::SYSTEM.len() + text.len());
    if most > left {
        none("over the cost limit");
        return (None, 0.0);
    }
    let question = Question {
        system: verdict::SYSTEM,
        text: &text,
        schema: &verdict::SCHEMA,
        effort: EFFORT,
    };
    let answer = match payment.ask(&question).await {
        Ok(answer) => answer,
        Err(err) => {
            none(&err.to_string());
            return (None, 0.0);
        }
    };
    let cost = payment::cost(model, &answer.usage);
    let given = answer.value.map_err(Error::Llm);
    match given.and_then(|value| verdict::verdict(value, findings, model)) {
        Ok(verdict) => (Some(verdict), cost),
        Err(err) => {
            none(&err.to_string());
            (None, cost)
        }
    }
}

/// Separates the material from the question. Nobody can know it before.
fn marker() -> Result<String> {
    let mut bytes = [0u8; parts::MARKER / 2];
    getrandom::fill(&mut bytes).map_err(|e| Error::Llm(format!("no random numbers: {e}")))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

async fn ask_part(
    part: &Part<'_>,
    material: &Material,
    overview: &str,
    payment: &Payment,
) -> Result<crate::llm::Answer> {
    let marker = marker()?;
    payment
        .ask(&Question {
            system: parts::SYSTEM,
            text: &part.question(&material.items, overview, &marker),
            schema: &parts::SCHEMA,
            effort: EFFORT,
        })
        .await
}
