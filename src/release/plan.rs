//! `communique release plan`: what a release would build, contain and publish.
//!
//! It only reads. The same configuration and version always give the same plan.

mod files;
mod print;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::Serialize;

use super::settings::reader::{At, Source, did_you_mean, quoted_list};
use super::settings::target::{Family, Runner, Target};
use super::settings::text::{self, Values};
use super::settings::{
    Auto, Build, BuildKind, BuildOptions, Command, Packslip, Publish, PublishKind, Settings,
    SignKind, Tool,
};
use crate::error::{Error, Result};

/// GitHub's limit for one matrix.
const MAX_JOBS: usize = 256;

/// The release that the plan is for.
#[derive(Debug, Clone)]
pub struct Release {
    /// Name of the project, for the heading.
    pub project: String,
    pub version: String,
    pub tag: String,
    pub commit: String,
}

/// Crates of the repository with their versions. `None`: not looked at.
pub type Manifests = Option<BTreeMap<String, Manifest>>;

#[derive(Debug, Clone)]
pub struct Manifest {
    pub version: String,
    pub publish: bool,
}

#[derive(Debug, Serialize)]
pub struct Plan {
    /// Version of the configuration's format. 0 isn't stable, and neither is
    /// this output.
    pub format: i64,
    pub project: String,
    pub version: String,
    pub tag: String,
    pub commit: String,
    pub prerelease: bool,
    /// When `release start` makes a scheduled release.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub due: Option<Due>,
    pub builds: Vec<PlannedBuild>,
    pub crates: Vec<PlannedCrate>,
    pub files: Vec<PlannedFile>,
    pub steps: Vec<Step>,
    pub matrix: Matrix,
    pub warnings: Vec<String>,
}

/// What depends on the commits since the last release, and so isn't decided here.
#[derive(Debug, Clone, Serialize)]
pub struct Due {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub every: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub types: Vec<String>,
    #[serde(rename = "if", skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PlannedBuild {
    pub build: String,
    pub target: String,
    /// The job in `matrix` that does it.
    pub job: String,
    pub runner: Runner,
    #[serde(rename = "type")]
    pub kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool: Option<Tool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub package: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub features: Vec<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub no_default_features: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<Command>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<Command>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    pub programs: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub check: Option<Check>,
    /// Newest glibc version that the programs may need.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub glibc: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Check {
    /// One for each program.
    pub commands: Vec<Command>,
    /// `None`: depends on a runner that isn't GitHub's.
    pub runs: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PlannedCrate {
    pub name: String,
    /// `None` when the plan was made without looking at the manifests.
    pub version: Option<String>,
    /// A tag of its own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum FileKind {
    Archive,
    /// A build's result that is published as it is.
    Build,
    Generated,
    Checksums,
    Packslip,
}

#[derive(Debug, Clone, Serialize)]
pub struct PlannedFile {
    pub name: String,
    pub kind: FileKind,
    /// The section that it comes from.
    pub from: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format: Option<&'static str>,
    /// Paths inside of an archive.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub contents: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variant: Option<String>,
    /// Command whose output the file gets.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<Command>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resource: Option<String>,
    /// The `sign` section that signs its programs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signed_by: Option<String>,
    /// Whether it is part of the GitHub release.
    pub published: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    /// Nothing is public.
    Prepare,
    /// Can't be taken back from here on.
    Before,
    Release,
    After,
    Finish,
}

#[derive(Debug, Clone, Serialize)]
pub struct Step {
    pub phase: Phase,
    pub name: String,
    pub summary: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<Command>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub check: Option<Command>,
    /// Names of the variables that the command gets.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub env: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub condition: Option<Condition>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Condition {
    #[serde(rename = "if")]
    pub code: String,
    pub result: bool,
}

/// GitHub's `strategy.matrix`.
#[derive(Debug, Default, Serialize)]
pub struct Matrix {
    pub include: Vec<Job>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Job {
    pub name: String,
    pub runner: Runner,
    pub builds: Vec<String>,
    pub targets: Vec<String>,
    /// Tools besides cargo that the job needs.
    pub tools: Vec<Tool>,
}

/// One build for one target.
struct Unit<'a> {
    build: &'a Build,
    target: &'a At<Target>,
    options: BuildOptions,
    runner: Runner,
    values: Values,
    programs: Vec<At<String>>,
    files: Vec<At<String>>,
}

impl Unit<'_> {
    fn exe(&self) -> &'static str {
        exe(self.target)
    }
}

fn exe(target: &Target) -> &'static str {
    if target.family == Family::Windows {
        ".exe"
    } else {
        ""
    }
}

/// Stands for the folder of a build's results. The real one is only known when
/// it runs.
const OUT: &str = "<out>";

fn render(source: &Source, text: &At<String>, values: &Values) -> Result<String> {
    text::render(text, values).map_err(|(message, help)| source.error(&text.span, message, help))
}

fn render_command(source: &Source, command: &At<Command>, values: &Values) -> Result<Command> {
    let render =
        |text: &String| render(source, &At::new(text.clone(), command.span.clone()), values);
    Ok(match &command.value {
        Command::Shell(text) => Command::Shell(render(text)?),
        Command::Program(words) => {
            Command::Program(words.iter().map(render).collect::<Result<_>>()?)
        }
    })
}

fn target_values(values: &Values, name: &str, target: &Target) -> Values {
    values
        .clone()
        .set("name", name)
        .set("target", &target.name)
        .set("os", &target.os)
        .set("arch", &target.arch)
        .set("exe", exe(target))
}

impl Plan {
    pub fn new(settings: &Settings, release: &Release, manifests: &Manifests) -> Result<Self> {
        let source = &settings.source;
        let values = Values::version(&release.version, &release.tag, &release.commit);
        let mut warnings = Vec::new();

        let units = units(settings, &values)?;
        let files = files::plan(settings, &values, &units, &mut warnings)?;
        let (jobs, job_of) = jobs(source, &units, &files.together)?;
        let builds = units
            .iter()
            .zip(&job_of)
            .map(|(unit, job)| planned_build(source, unit, &jobs[*job].name))
            .collect::<Result<Vec<_>>>()?;
        warnings.extend(unit_warnings(&units));

        let crates = crates(settings, &values, manifests, &release.tag)?;
        let mut matrix = Matrix { include: jobs };
        if let Some(runner) = settings.publishes.iter().find_map(|p| match &p.kind {
            PublishKind::Crates(crates) => Some(crates.runner.clone()),
            _ => None,
        }) {
            // Packs and compiles the crates before anything is published.
            matrix.include.push(Job {
                name: "crates".into(),
                runner,
                builds: Vec::new(),
                targets: Vec::new(),
                tools: Vec::new(),
            });
        }
        if matrix.include.len() > MAX_JOBS {
            return Err(Error::Config(format!(
                "the release needs {} jobs, and GitHub allows {MAX_JOBS} in one matrix. \
                 Set `jobs = \"runner\"` in a build to put its targets into one job",
                matrix.include.len()
            )));
        }
        let steps = steps(settings, &values, &files, &crates, &mut warnings)?;
        let rule = &settings.release;
        let due = Due {
            every: rule.every.as_ref().map(|v| v.value.clone()),
            types: rule
                .types
                .iter()
                .flatten()
                .map(|v| v.value.clone())
                .collect(),
            code: rule.condition.as_ref().map(|v| v.value.clone()),
        };
        let has_rule = due.every.is_some() || !due.types.is_empty() || due.code.is_some();
        Ok(Self {
            due: has_rule.then_some(due),
            format: super::settings::FORMAT,
            project: release.project.clone(),
            version: release.version.clone(),
            tag: release.tag.clone(),
            commit: release.commit.clone(),
            prerelease: is_prerelease(settings, &values),
            builds,
            crates,
            files: files.files,
            steps,
            matrix,
            warnings,
        })
    }

    /// Names of the files that the GitHub release would have.
    pub fn published(&self) -> BTreeSet<&str> {
        self.files
            .iter()
            .filter(|file| file.published)
            .map(|file| file.name.as_str())
            .collect()
    }
}

/// Check that the settings fit each other, with a made-up version.
pub fn check(settings: &Settings) -> Result<()> {
    let version = "1.2.3";
    // Put together like the tag of a real release.
    let (before, after) = settings
        .release
        .tag
        .as_ref()
        .and_then(|tag| super::settings::tag_parts(tag))
        .unwrap_or(("v", ""));
    let tag = format!("{before}{version}{after}");
    let release = Release {
        project: String::new(),
        version: version.into(),
        tag,
        commit: "0".repeat(40),
    };
    Plan::new(settings, &release, &None).map(drop)
}

/// Look for the files that the settings name. Only the ones that nothing could
/// still make are errors.
pub fn check_files(settings: &Settings, root: &Path, plan: &mut Plan) -> Result<()> {
    let source = &settings.source;
    let missing = |path: &str| !root.join(path).exists();
    let require = |path: &At<String>, what: &str| {
        if missing(path) {
            return Err(source.error(
                &path.span,
                format!("{what} \"{}\" doesn't exist", path.value),
                "The path is taken from the top of the repository.",
            ));
        }
        Ok(())
    };
    for sign in &settings.signs {
        if let SignKind::Apple(apple) = &sign.kind
            && let Some(path) = &apple.entitlements
        {
            require(path, "the file")?;
        }
    }
    for path in [&settings.notes.file, &settings.notes.footer]
        .into_iter()
        .flatten()
    {
        require(path, "the file")?;
    }
    for publish in &settings.publishes {
        if let PublishKind::Action(action) = &publish.kind {
            for path in action.actions.iter().chain(&action.examples) {
                require(path, "the file")?;
            }
        }
    }
    let mut seen = BTreeSet::new();
    for archive in &settings.archives {
        let options = std::iter::once(&archive.options).chain(archive.on.iter().map(|(_, o)| o));
        for copy in options.flat_map(|options| options.files.iter().flatten()) {
            if !copy.from.contains("{{") && missing(&copy.from) && seen.insert(&copy.from) {
                plan.warnings.push(format!(
                    "{} isn't in the repository. A build has to make it, for example with `before`",
                    copy.from
                ));
            }
        }
    }
    Ok(())
}

fn is_prerelease(settings: &Settings, values: &Values) -> bool {
    settings
        .publishes
        .iter()
        .find_map(|publish| match &publish.kind {
            PublishKind::GitHub(github) => match github.prerelease {
                Auto::Fixed(fixed) => Some(fixed),
                Auto::Auto => None,
            },
            _ => None,
        })
        .unwrap_or_else(|| !values.get("prerelease").is_empty())
}

fn units<'a>(settings: &'a Settings, values: &Values) -> Result<Vec<Unit<'a>>> {
    let source = &settings.source;
    let mut units = Vec::new();
    for build in &settings.builds {
        for target in &build.targets {
            let options = build.for_target(target);
            let values = target_values(values, &build.name, target).set("out", OUT);
            let files = options
                .files
                .iter()
                .flatten()
                .map(|file| {
                    let name = At::new(render(source, file, &values)?, file.span.clone());
                    check_name(source, &name)?;
                    Ok(name)
                })
                .collect::<Result<_>>()?;
            let runner = options
                .runner
                .as_ref()
                .map(|runner| runner.value.clone())
                .or_else(|| Runner::default_for(target.family))
                .expect("checked while reading");
            units.push(Unit {
                build,
                target,
                runner,
                values,
                programs: build.bins(&options),
                files,
                options,
            });
        }
    }
    Ok(units)
}

/// A rendered name of a file.
fn check_name(source: &Source, name: &At<String>) -> Result<()> {
    if super::settings::is_file_name(name) {
        return Ok(());
    }
    Err(source.error(
        &name.span,
        format!("this gives the file name \"{}\"", name.value),
        "GitHub changes such a name. Use letters, digits, `-`, `_`, `.`, `@` and `+`.",
    ))
}

fn planned_build(source: &Source, unit: &Unit, job: &str) -> Result<PlannedBuild> {
    let options = &unit.options;
    let command = |command: &Option<At<Command>>| {
        command
            .as_ref()
            .map(|command| render_command(source, command, &unit.values))
            .transpose()
    };
    let check = match &options.check {
        Some(check) => {
            let mut commands: Vec<Command> = Vec::new();
            for program in &unit.programs {
                let file = format!("{}{}", program.value, unit.exe());
                let values = unit
                    .values
                    .clone()
                    .set("bin", format!("{OUT}/{file}"))
                    .set("bin_name", &program.value);
                let command = render_command(source, check, &values)?;
                // A check that doesn't name the program runs once.
                if !commands.contains(&command) {
                    commands.push(command);
                }
            }
            Some(Check {
                commands,
                runs: unit.runner.can_run(unit.target),
            })
        }
        None => None,
    };
    let rust = unit.build.kind == BuildKind::Rust;
    Ok(PlannedBuild {
        build: unit.build.name.value.clone(),
        target: unit.target.name.clone(),
        job: job.to_string(),
        runner: unit.runner.clone(),
        kind: if rust { "rust" } else { "command" },
        tool: rust.then(|| tool(unit)),
        package: rust.then(|| unit.build.package.value.clone()),
        profile: rust.then(|| {
            options
                .profile
                .as_ref()
                .map_or("release", |profile| profile.as_str())
                .to_string()
        }),
        features: options.features.iter().map(|f| f.value.clone()).collect(),
        no_default_features: options
            .no_default_features
            .as_ref()
            .is_some_and(|v| v.value),
        before: command(&options.before)?,
        command: command(&options.command)?,
        env: options
            .env
            .iter()
            .map(|(name, value)| Ok((name.value.clone(), render(source, value, &unit.values)?)))
            .collect::<Result<_>>()?,
        programs: unit
            .programs
            .iter()
            .map(|program| format!("{}{}", program.value, unit.exe()))
            .collect(),
        files: unit.files.iter().map(|file| file.value.clone()).collect(),
        check,
        glibc: options
            .glibc
            .as_ref()
            .filter(|_| {
                unit.target.family == Family::Linux
                    && unit.target.libc != Some(super::settings::target::Libc::Musl)
            })
            .map(|glibc| glibc.value.clone()),
    })
}

fn tool(unit: &Unit) -> Tool {
    unit.options
        .tool
        .as_ref()
        .map_or(Tool::Cargo, |tool| tool.value)
}

/// Builds that can't work with GitHub's own runners. These are only warnings,
/// because a step before the build can install what is missing.
fn unit_warnings(units: &[Unit]) -> Vec<String> {
    let mut warnings = Vec::new();
    for unit in units.iter().filter(|u| u.build.kind == BuildKind::Rust) {
        let (target, runner) = (&unit.target.value, &unit.runner);
        let name = format!("build.{} for {}", unit.build.name.value, target.name);
        match tool(unit) {
            Tool::Cargo if runner.cargo_builds(target) == Some(false) => {
                let advice = match target.family {
                    Family::Linux | Family::Freebsd => {
                        "Set `tool = \"cross\"`, use a runner of that kind"
                    }
                    _ => "Use a runner of that kind",
                };
                warnings.push(format!(
                    "{name}: plain cargo on {runner} can't link it. {advice}, or install a linker \
                     before the build"
                ));
            }
            Tool::Cross if matches!(target.family, Family::Macos) || target.is_msvc() => {
                warnings.push(format!(
                    "{name}: cross has no image for it. Use `tool = \"cargo\"` on a runner of \
                     that kind"
                ));
            }
            Tool::Cross if runner.has_docker() == Some(false) => {
                warnings.push(format!(
                    "{name}: cross needs Docker, which {runner} doesn't have. Use a Linux runner"
                ));
            }
            Tool::Zigbuild if target.is_msvc() => warnings.push(format!(
                "{name}: zigbuild can't build for MSVC. Use `tool = \"cargo\"` on Windows"
            )),
            _ => {}
        }
    }
    warnings
}

/// Put the builds into jobs. `together` has the builds that go into the same
/// archive, which have to be on one machine.
fn jobs(
    source: &Source,
    units: &[Unit],
    together: &[(At<String>, Vec<usize>)],
) -> Result<(Vec<Job>, Vec<usize>)> {
    // Every unit starts alone, and points to the first one of its group.
    let mut group: Vec<usize> = (0..units.len()).collect();
    let mut join = |a: usize, b: usize| {
        let (a, b) = (group[a], group[b]);
        let (first, second) = (a.min(b), a.max(b));
        for other in group.iter_mut().filter(|g| **g == second) {
            *other = first;
        }
    };
    for (archive, members) in together {
        for pair in members.windows(2) {
            let (a, b) = (&units[pair[0]], &units[pair[1]]);
            if a.runner != b.runner {
                return Err(source.error(
                    &archive.span,
                    format!(
                        "archive.{} packs {} and {} for {}, but they use different runners",
                        archive.value, a.build.name.value, b.build.name.value, a.target.name
                    ),
                    format!(
                        "One job builds everything in an archive. Set the same `runner`; now they \
                         are {} and {}.",
                        a.runner, b.runner
                    ),
                ));
            }
            join(pair[0], pair[1]);
        }
    }
    for (i, a) in units.iter().enumerate() {
        for (j, b) in units.iter().enumerate().skip(i + 1) {
            if a.build.jobs_by_runner && a.build.name == b.build.name && a.runner == b.runner {
                join(i, j);
            }
        }
    }
    let mut jobs: Vec<Job> = Vec::new();
    let mut leaders = Vec::new();
    let mut job_of = Vec::new();
    for (unit, leader) in units.iter().zip(&group) {
        let index = match leaders.iter().position(|l| l == leader) {
            Some(index) => index,
            None => {
                leaders.push(*leader);
                jobs.push(Job {
                    name: String::new(),
                    runner: unit.runner.clone(),
                    builds: Vec::new(),
                    targets: Vec::new(),
                    tools: Vec::new(),
                });
                jobs.len() - 1
            }
        };
        let job = &mut jobs[index];
        let mut add = |list: fn(&mut Job) -> &mut Vec<String>, value: &String| {
            let list = list(job);
            if !list.contains(value) {
                list.push(value.clone());
            }
        };
        add(|job| &mut job.builds, &unit.build.name.value);
        add(|job| &mut job.targets, &unit.target.name);
        if unit.build.kind == BuildKind::Rust {
            let tool = tool(unit);
            if tool != Tool::Cargo && !job.tools.contains(&tool) {
                job.tools.push(tool);
            }
        }
        job_of.push(index);
    }
    for job in &mut jobs {
        let place = match &job.targets[..] {
            [target] => target.clone(),
            _ => match &job.runner {
                Runner::One(name) => name.clone(),
                Runner::Labels(labels) => labels.join("-"),
            },
        };
        job.name = format!("{}-{place}", job.builds[0]);
    }
    // One build can lead several jobs on the same runner. Its first target is in
    // only one of them.
    let names: Vec<_> = jobs.iter().map(|job| job.name.clone()).collect();
    for job in &mut jobs {
        if names.iter().filter(|name| **name == job.name).count() > 1 {
            job.name = format!("{}-{}", job.name, job.targets[0]);
        }
    }
    // Another build can still have such a name.
    let mut seen = BTreeSet::new();
    for job in &mut jobs {
        let name = job.name.clone();
        for number in 2.. {
            if seen.insert(job.name.clone()) {
                break;
            }
            job.name = format!("{name}-{number}");
        }
    }
    Ok((jobs, job_of))
}

fn crates(
    settings: &Settings,
    values: &Values,
    manifests: &Manifests,
    release_tag: &str,
) -> Result<Vec<PlannedCrate>> {
    let source = &settings.source;
    let known: Vec<&str> = manifests
        .iter()
        .flat_map(|m| m.keys().map(String::as_str))
        .collect();
    let find = |name: &At<String>| -> Result<Option<&Manifest>> {
        let Some(manifests) = manifests else {
            return Ok(None);
        };
        match manifests.get(&name.value) {
            Some(manifest) => Ok(Some(manifest)),
            None => Err(source.error(
                &name.span,
                format!("this repository has no crate named {}", name.value),
                format!(
                    "{}Its crates are {}.",
                    did_you_mean(name, &known),
                    quoted_list(&known, '`')
                ),
            )),
        }
    };
    for build in &settings.builds {
        if build.kind == BuildKind::Rust {
            find(&build.package)?;
        }
    }
    let mut planned: Vec<PlannedCrate> = Vec::new();
    for publish in &settings.publishes {
        let PublishKind::Crates(crates) = &publish.kind else {
            continue;
        };
        for package in &crates.packages {
            let manifest = find(&package.name)?;
            if manifest.is_some_and(|manifest| !manifest.publish) {
                return Err(source.error(
                    &package.name.span,
                    format!(
                        "`publish` in the Cargo.toml of {} doesn't allow crates.io",
                        package.name.value
                    ),
                    "Remove it from `packages`, or allow it in the manifest.",
                ));
            }
            let version = manifest.map(|manifest| manifest.version.clone());
            let tag = match &package.tag {
                Some(tag) => {
                    // Without the manifest, the release's version stands in.
                    let version = version.as_deref().unwrap_or(values.get("version"));
                    let values =
                        Values::version(version, "", "").set("package", &package.name.value);
                    let rendered = render(source, tag, &values)?;
                    if rendered == release_tag {
                        return Err(source.error(
                            &tag.span,
                            format!(
                                "the tag {rendered} of {} looks like one of the release",
                                package.name.value
                            ),
                            "Put the crate's name into it, such as \
                             \"{{ package }}-v{{ version }}\".",
                        ));
                    }
                    // Only real versions show whether two crates collide.
                    if manifest.is_some()
                        && planned.iter().any(|c| c.tag.as_ref() == Some(&rendered))
                    {
                        return Err(source.error(
                            &tag.span,
                            format!("the tag {rendered} would be used twice"),
                            "Put the crate's name into it, such as \
                             \"{{ package }}-v{{ version }}\".",
                        ));
                    }
                    Some(rendered)
                }
                None => None,
            };
            planned.push(PlannedCrate {
                name: package.name.value.clone(),
                version,
                tag,
            });
        }
    }
    Ok(planned)
}

fn steps(
    settings: &Settings,
    values: &Values,
    files: &files::Files,
    crates: &[PlannedCrate],
    warnings: &mut Vec<String>,
) -> Result<Vec<Step>> {
    let source = &settings.source;
    let step = |phase, name: &str, summary: String| Step {
        phase,
        name: name.to_string(),
        summary,
        command: None,
        check: None,
        env: Vec::new(),
        files: Vec::new(),
        condition: None,
    };
    let find = |kind: &str| settings.publishes.iter().find(|p| p.kind.name() == kind);
    let action = find("github-action").and_then(|publish| match &publish.kind {
        PublishKind::Action(action) => Some(action),
        _ => None,
    });
    let latest = find("github").map(|publish| match &publish.kind {
        PublishKind::GitHub(github) => github.latest,
        _ => Auto::Auto,
    });
    let has_release = latest.is_some();
    let latest = latest.unwrap_or(Auto::Auto);
    let packslip = if files.files.iter().any(|f| f.kind == FileKind::Packslip) {
        let default = Packslip::default();
        let packslip = find("packslip").map_or(&default, |publish| match &publish.kind {
            PublishKind::Packslip(packslip) => packslip,
            _ => &default,
        });
        let mut text = ", including the packslip".to_string();
        if !packslip.attest {
            text += " without attestations";
        }
        if !packslip.require.is_empty() {
            let needs: Vec<_> = packslip.require.iter().map(|r| r.as_str()).collect();
            text += &format!(", which requires {}", needs.join(", "));
        }
        text
    } else {
        String::new()
    };
    let published = files.files.iter().filter(|file| file.published).count();

    let mut steps = Vec::new();
    for sign in &settings.signs {
        if let SignKind::Apple(apple) = &sign.kind {
            // Only to notice a mistake in the template.
            let values = values
                .clone()
                .set("name", &sign.name.value)
                .set("bin_name", "program");
            render(source, &apple.identifier, &values)?;
        }
        let signed: Vec<_> = files
            .files
            .iter()
            .filter(|file| file.signed_by.as_ref() == Some(&sign.name.value))
            .map(|file| file.name.clone())
            .collect();
        let how = match &sign.kind {
            SignKind::Apple(apple) if apple.notarize => format!(
                "signed as \"{}\" and checked by Apple",
                apple.identity.value
            ),
            SignKind::Apple(apple) => format!(
                "signed as \"{}\", without Apple's check",
                apple.identity.value
            ),
            SignKind::External => "signed by a job of your own".into(),
        };
        steps.push(Step {
            files: signed.clone(),
            ..step(
                Phase::Prepare,
                &format!("sign.{}", sign.name.value),
                format!("{} {how}", count(signed.len(), "file")),
            )
        });
    }
    if has_release {
        let notes = match (&settings.notes.file, settings.notes.fallback) {
            (Some(file), _) => format!("notes from {}", file.value),
            (None, true) => "notes by the model, or the simple text if it fails".into(),
            (None, false) => "notes by the model".into(),
        };
        steps.push(step(Phase::Prepare, "notes", notes));
        if let Some(file) = action.and_then(|action| action.checksums.as_ref()) {
            steps.push(step(
                Phase::Prepare,
                "seal",
                format!("a second commit with the checksums in {}", file.value),
            ));
        }
        steps.push(step(
            Phase::Prepare,
            "stage",
            format!("GitHub draft with {}{packslip}", count(published, "file")),
        ));
    }
    let (mut before, mut after) = (Vec::new(), Vec::new());
    for publish in &settings.publishes {
        match &publish.kind {
            PublishKind::Crates(settings) => before.push(Step {
                files: settings.generated.iter().map(|f| f.value.clone()).collect(),
                ..step(
                    Phase::Before,
                    &format!("publish.{}", publish.name.value),
                    format!(
                        "{} to crates.io, without the versions it already has",
                        count(crates.len(), "crate")
                    ),
                )
            }),
            PublishKind::Command(channel) => {
                let step = channel_step(source, values, publish, files)?;
                if channel.check.is_none() && step.condition.as_ref().is_none_or(|c| c.result) {
                    warnings.push(format!(
                        "publish.{} has no `check`, so a repeated release stops there and asks",
                        publish.name.value
                    ));
                }
                if channel.before {
                    before.push(step);
                } else {
                    after.push(step);
                }
            }
            PublishKind::Action(action) if action.major_tag => {
                let major = format!("v{}", values.get("major"));
                after.push(step(
                    Phase::After,
                    &format!("publish.{}", publish.name.value),
                    if values.get("prerelease").is_empty() {
                        format!("move the tag {major} to this release, unless it is at a newer one")
                    } else {
                        format!("the tag {major} stays, because this is a pre-release")
                    },
                ));
            }
            _ => {}
        }
    }
    steps.append(&mut before);
    if has_release {
        steps.push(step(
            Phase::Release,
            "publish.github",
            format!(
                "the GitHub release{} and its tag {}",
                match latest {
                    // GitHub's latest release is never a pre-release.
                    Auto::Fixed(true) if values.get("prerelease").is_empty() => {
                        ", as the latest one,"
                    }
                    Auto::Fixed(true) => ", not as the latest one because it is a pre-release,",
                    Auto::Fixed(false) => ", not as the latest one,",
                    Auto::Auto => "",
                },
                values.get("tag")
            ),
        ));
    } else if !settings.publishes.is_empty() {
        warnings.push(
            "without [publish.github] there is no GitHub release, and nothing makes the tag".into(),
        );
    }
    steps.append(&mut after);
    if has_release {
        steps.push(step(
            Phase::Finish,
            "finish",
            "merge the release branch back".into(),
        ));
    }
    Ok(steps)
}

pub fn count(number: usize, what: &str) -> String {
    format!("{number} {what}{}", if number == 1 { "" } else { "s" })
}

fn channel_step(
    source: &Source,
    values: &Values,
    publish: &Publish,
    files: &files::Files,
) -> Result<Step> {
    let PublishKind::Command(channel) = &publish.kind else {
        unreachable!("the caller matched it");
    };
    let values = values.clone().set("name", &publish.name.value);
    let condition = match &channel.condition {
        Some(code) => Some(Condition {
            code: code.value.clone(),
            result: text::evaluate(code, text::version_facts(&values))
                .map_err(|(message, help)| source.error(&code.span, message, help))?,
        }),
        None => None,
    };
    let mut needed = Vec::new();
    for name in &channel.files {
        needed.extend(files.of(name).into_iter().flatten().cloned());
    }
    let summary = match &condition {
        Some(condition) if !condition.result => "left out",
        _ => "your own command",
    };
    Ok(Step {
        phase: if channel.before {
            Phase::Before
        } else {
            Phase::After
        },
        name: format!("publish.{}", publish.name.value),
        summary: summary.into(),
        command: Some(render_command(source, &channel.command, &values)?),
        check: channel
            .check
            .as_ref()
            .map(|check| render_command(source, check, &values))
            .transpose()?,
        env: channel.env.iter().map(|name| name.value.clone()).collect(),
        files: needed,
        condition,
    })
}
