//! The part of `communique.toml` that says what a release contains.
//!
//! It is only read with `format = 0` under `[release]`, and is not stable yet.
//! This module reads the settings and checks each by itself. `plan` puts them
//! together and checks that they fit each other.

pub mod reader;
pub mod target;
#[cfg(test)]
mod tests;
pub mod text;

use std::path::{Component, Path};
use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;

use crate::error::Result;
use reader::{At, Section, Source, did_you_mean, quoted_list};
use target::{Family, Runner, SELECTORS, Selector, Target};
use text::VERSION;

/// The only version of the format so far.
pub const FORMAT: i64 = 0;

/// Sections that need `format`.
const SECTIONS: &[&str] = &[
    "build",
    "archive",
    "generate",
    "checksums",
    "sign",
    "notes",
    "publish",
];

const BUILD_VALUES: &[&str] = &["name", "target", "os", "arch", "exe", "out"];
const CHECK_VALUES: &[&str] = &[
    "name", "target", "os", "arch", "exe", "out", "bin", "bin_name",
];
const ARCHIVE_VALUES: &[&str] = &["name", "target", "os", "arch", "platform"];
const GENERATE_VALUES: &[&str] = &["name", "target", "os", "arch", "exe", "bin", "bin_name"];

/// Values of a condition in `[release]`, besides the version's.
const RELEASE_FACTS: &[&str] = &["days", "commits", "types", "breaking"];

#[derive(Debug, Clone)]
pub struct Settings {
    pub source: Source,
    pub release: ReleaseRule,
    pub builds: Vec<Build>,
    pub archives: Vec<Archive>,
    pub generates: Vec<Generate>,
    pub checksums: Option<Checksums>,
    pub signs: Vec<Sign>,
    pub notes: Notes,
    pub publishes: Vec<Publish>,
}

/// When a release is due.
#[derive(Debug, Clone, Default)]
pub struct ReleaseRule {
    /// Template of the release tag, when it isn't the usual one.
    pub tag: Option<At<String>>,
    pub every: Option<At<String>>,
    pub types: Option<Vec<At<String>>>,
    pub condition: Option<At<String>>,
}

/// A command for bash, or a program with its arguments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum Command {
    Shell(String),
    Program(Vec<String>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuildKind {
    Rust,
    Command,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Tool {
    Cargo,
    Cross,
    Zigbuild,
}

#[derive(Debug, Clone)]
pub struct Build {
    pub name: At<String>,
    pub kind: BuildKind,
    pub package: At<String>,
    pub targets: Vec<At<Target>>,
    /// One job for all targets on the same runner.
    pub jobs_by_runner: bool,
    pub options: BuildOptions,
    pub on: Vec<(At<Selector>, BuildOptions)>,
}

/// Settings of a build that can differ between targets.
#[derive(Debug, Clone, Default)]
pub struct BuildOptions {
    pub bins: Option<Vec<At<String>>>,
    pub runner: Option<At<Runner>>,
    pub before: Option<At<Command>>,
    pub env: Vec<(At<String>, At<String>)>,
    pub check: Option<At<Command>>,
    pub glibc: Option<At<String>>,
    pub features: Vec<At<String>>,
    pub no_default_features: Option<At<bool>>,
    pub profile: Option<At<String>>,
    pub tool: Option<At<Tool>>,
    pub command: Option<At<Command>>,
    pub files: Option<Vec<At<String>>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    TarGz,
    TarXz,
    TarZst,
    Zip,
    Binary,
}

impl Format {
    pub fn name(self) -> &'static str {
        match self {
            Self::TarGz => "tar.gz",
            Self::TarXz => "tar.xz",
            Self::TarZst => "tar.zst",
            Self::Zip => "zip",
            Self::Binary => "binary",
        }
    }
}

const FORMATS: &[(&str, Format)] = &[
    ("tar.gz", Format::TarGz),
    ("tar.xz", Format::TarXz),
    ("tar.zst", Format::TarZst),
    ("zip", Format::Zip),
    ("binary", Format::Binary),
];

#[derive(Debug, Clone)]
pub struct Archive {
    pub name: At<String>,
    /// `None`: the build with the same name.
    pub builds: Option<Vec<At<String>>>,
    pub platforms: Vec<(At<String>, At<String>)>,
    pub variant: Option<At<String>>,
    pub options: ArchiveOptions,
    pub on: Vec<(At<Selector>, ArchiveOptions)>,
}

/// A file of the repository and its place in the archive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Copy {
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone, Default)]
pub struct ArchiveOptions {
    pub file_name: Option<At<String>>,
    pub format: Option<At<Format>>,
    pub files: Option<Vec<At<Copy>>>,
    pub dir: Option<At<String>>,
    pub links: Option<Vec<(At<String>, At<String>)>>,
}

#[derive(Debug, Clone)]
pub struct Generate {
    pub name: At<String>,
    pub archive: At<String>,
    pub target: At<String>,
    pub files: Vec<GeneratedFile>,
}

#[derive(Debug, Clone)]
pub struct GeneratedFile {
    pub name: At<String>,
    pub run: At<Command>,
    pub resource: Option<At<String>>,
}

#[derive(Debug, Clone)]
pub struct Checksums {
    pub file: At<String>,
    pub sha512: bool,
}

#[derive(Debug, Clone)]
pub struct Sign {
    pub name: At<String>,
    pub archives: Option<Vec<At<String>>>,
    pub on: Vec<At<Selector>>,
    pub kind: SignKind,
}

#[derive(Debug, Clone)]
pub enum SignKind {
    Apple(Box<Apple>),
    External,
}

#[derive(Debug, Clone)]
pub struct Apple {
    pub identity: At<String>,
    pub identifier: At<String>,
    pub entitlements: Option<At<String>>,
    pub notarize: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Notes {
    /// Text of the project's own instead of the model's.
    pub file: Option<At<String>>,
    pub footer: Option<At<String>>,
    pub fallback: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Auto {
    Auto,
    Fixed(bool),
}

#[derive(Debug, Clone)]
pub struct Publish {
    pub name: At<String>,
    pub kind: PublishKind,
}

#[derive(Debug, Clone)]
pub enum PublishKind {
    GitHub(GitHub),
    Packslip(Packslip),
    Crates(Crates),
    Action(Action),
    Command(Box<Channel>),
}

impl PublishKind {
    pub fn name(&self) -> &'static str {
        match self {
            Self::GitHub(_) => "github",
            Self::Packslip(_) => "packslip",
            Self::Crates(_) => "crates-io",
            Self::Action(_) => "github-action",
            Self::Command(_) => "command",
        }
    }
}

const PUBLISH_TYPES: &[&str] = &[
    "github",
    "packslip",
    "crates-io",
    "github-action",
    "command",
];

#[derive(Debug, Clone)]
pub struct GitHub {
    pub files: Option<Vec<At<String>>>,
    pub prerelease: Auto,
    pub latest: Auto,
}

#[derive(Debug, Clone)]
pub struct Packslip {
    pub enabled: bool,
    pub archives: Option<Vec<At<String>>>,
    pub resources: Vec<(At<String>, At<String>)>,
    pub require: Vec<At<String>>,
    pub manifest: Option<At<String>>,
    pub attest: bool,
    pub signer: Option<At<String>>,
}

impl Default for Packslip {
    fn default() -> Self {
        Self {
            enabled: true,
            archives: None,
            resources: Vec::new(),
            require: Vec::new(),
            manifest: None,
            attest: true,
            signer: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Crates {
    pub packages: Vec<Crate>,
    pub generated: Vec<At<String>>,
    pub runner: Runner,
}

#[derive(Debug, Clone)]
pub struct Crate {
    pub name: At<String>,
    /// Template for a tag of its own.
    pub tag: Option<At<String>>,
}

#[derive(Debug, Clone)]
pub struct Action {
    pub actions: Vec<At<String>>,
    pub major_tag: bool,
    pub checksums: Option<At<String>>,
    pub examples: Vec<At<String>>,
}

/// A publishing step of the project's own.
#[derive(Debug, Clone)]
pub struct Channel {
    pub command: At<Command>,
    pub check: Option<At<Command>>,
    pub before: bool,
    pub condition: Option<At<String>>,
    pub env: Vec<At<String>>,
    pub files: Vec<At<String>>,
}

/// Read the file's release settings. `None` when it has no `format`.
pub fn read(source: Source) -> Result<Option<Settings>> {
    let (release, sections) = {
        let document = source.parse()?;
        let root = Section::new(&source, String::new(), 0..0, document.get_ref());
        let Some(release) = root.table("release")? else {
            return Ok(None);
        };
        if release.get("format").is_none() {
            return Ok(None);
        }
        let release = read_release(&release)?;
        // Settings of the other commands. Serde reads them, and only an
        // unknown one would go unnoticed.
        for key in ["system_extra", "context"] {
            root.get(key);
        }
        if let Some(defaults) = root.table("defaults")? {
            for key in crate::config::DEFAULTS {
                defaults.get(key);
            }
            defaults.finish(&[])?;
        }
        for key in ["packages", "rules", "review"] {
            root.get(key);
        }
        let sections = read_sections(&root)?;
        root.finish(&[])?;
        (release, sections)
    };
    Ok(Some(Settings {
        source,
        release,
        ..sections
    }))
}

/// What a file without `format` has that is ignored.
pub fn ignored(source: &Source) -> Vec<String> {
    let Ok(document) = source.parse() else {
        return Vec::new();
    };
    let root = Section::new(source, String::new(), 0..0, document.get_ref());
    if let Ok(Some(release)) = root.table("release")
        && release.get("format").is_some()
    {
        return Vec::new();
    }
    let mut ignored = Vec::new();
    let known = [
        "system_extra",
        "context",
        "defaults",
        "packages",
        "rules",
        "release",
        "review",
    ];
    for (key, _) in root.keys() {
        if SECTIONS.contains(&key) {
            ignored.push(format!("[{key}] is ignored without `format` in [release]"));
        } else if !known.contains(&key) {
            ignored.push(format!(
                "`{key}` isn't a setting. {}",
                did_you_mean(key, &known)
            ));
        }
    }
    if let Ok(Some(defaults)) = root.table("defaults") {
        for (key, _) in defaults.keys() {
            if !crate::config::DEFAULTS.contains(&key) {
                ignored.push(format!(
                    "`defaults.{key}` isn't a setting. {}",
                    did_you_mean(key, crate::config::DEFAULTS)
                ));
            }
        }
    }
    ignored
}

fn read_release(section: &Section) -> Result<ReleaseRule> {
    let (_, format) = section.get("format").expect("the caller looked");
    match format.get_ref().as_integer().map(|n| n.as_str()) {
        Some("0") => {}
        Some(other) => {
            return Err(section.error(
                &format.span(),
                format!("this communique doesn't know format {other}"),
                format!(
                    "Write `format = {FORMAT}`, or use a newer communique than {}.",
                    env!("CARGO_PKG_VERSION")
                ),
            ));
        }
        None => return Err(section.wrong_type("format", "a number", format)),
    }
    for key in ["version", "after_version", "version_command", "base"] {
        section.str(key)?;
    }
    for key in ["version_files", "labels", "checks"] {
        section.strs(key)?;
    }
    let tag = section.str("tag")?;
    if let Some(tag) = &tag {
        check_text(section, tag, &["version"])?;
        if tag_parts(tag).is_none() {
            return Err(section.error(
                &tag.span,
                "`release.tag` must be text with `{{ version }}` in it once",
                "communique also has to read the version back out of a tag. \
                 Write for example `tag = \"v{{ version }}\"`.",
            ));
        }
    }
    for tag in section.strs("moving_tags")?.iter().flatten() {
        check_text(section, tag, &["major"])?;
    }
    if let Some(title) = section.str("title")? {
        let known: Vec<_> = VERSION.iter().copied().filter(|v| *v != "commit").collect();
        check_text(section, &title, &known)?;
        if !text::uses_any(&title, &["version", "tag", "major", "minor", "patch"]) {
            return Err(section.error(
                &title.span,
                "`release.title` doesn't name the version",
                "Write for example `title = \"chore: release {{ version }}\"`.",
            ));
        }
    }
    let rule = ReleaseRule {
        tag,
        every: section.str("every")?,
        types: section.some_strs("types")?,
        condition: section.str("if")?,
    };
    if let Some(every) = &rule.every {
        check_time(section, every, "every", "dhw", "\"7d\"")?;
    }
    if let Some(condition) = &rule.condition {
        if rule.every.is_some() || rule.types.is_some() {
            return Err(section.error(
                &condition.span,
                "`release.if` replaces `every` and `types`",
                "Keep either the condition or the two simple settings.",
            ));
        }
        let known: Vec<_> = VERSION.iter().chain(RELEASE_FACTS).copied().collect();
        check_condition(section, condition, &known)?;
    }
    section.finish(&[])?;
    Ok(rule)
}

/// The text before and after the version.
pub fn tag_parts(tag: &str) -> Option<(&str, &str)> {
    static TAG: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^([^{}]*)\{\{-?\s*version\s*-?\}\}([^{}]*)$").unwrap());
    let found = TAG.captures(tag)?;
    Some((found.get(1)?.as_str(), found.get(2)?.as_str()))
}

fn read_sections(root: &Section) -> Result<Settings> {
    let mut settings = Settings {
        source: root.source.clone(),
        release: ReleaseRule::default(),
        builds: Vec::new(),
        archives: Vec::new(),
        generates: Vec::new(),
        checksums: None,
        signs: Vec::new(),
        notes: Notes::default(),
        publishes: Vec::new(),
    };
    if let Some(builds) = root.table("build")? {
        for (name, section) in builds.children()? {
            settings.builds.push(read_build(name, &section)?);
        }
    }
    if let Some(archives) = root.table("archive")? {
        for (name, section) in archives.children()? {
            settings.archives.push(read_archive(name, &section)?);
        }
    }
    if let Some(generates) = root.table("generate")? {
        for (name, section) in generates.children()? {
            settings.generates.push(read_generate(name, &section)?);
        }
    }
    if let Some(section) = root.table("checksums")? {
        let file = section.required(section.str("file")?, "file", "\"SHA256SUMS\"")?;
        check_text(&section, &file, VERSION)?;
        let sha512 = section.choice("algorithm", &[("sha256", false), ("sha512", true)])?;
        section.finish(&[])?;
        settings.checksums = Some(Checksums {
            file,
            sha512: sha512.is_some_and(|v| v.value),
        });
    }
    if let Some(signs) = root.table("sign")? {
        for (name, section) in signs.children()? {
            settings.signs.push(read_sign(name, &section)?);
        }
    }
    if let Some(section) = root.table("notes")? {
        settings.notes = read_notes(&section)?;
    }
    if let Some(publishes) = root.table("publish")? {
        for (name, section) in publishes.children()? {
            let publish = read_publish(name, &section)?;
            // Only a project's own commands can be several.
            let kind = publish.kind.name();
            if kind != "command"
                && let Some(other) = settings.publishes.iter().find(|p| p.kind.name() == kind)
            {
                return Err(section.error(
                    &publish.name.span,
                    format!(
                        "publish.{} and publish.{} both have the type \"{kind}\"",
                        other.name.value, publish.name.value
                    ),
                    "A release has only one of these. Join the two sections.",
                ));
            }
            settings.publishes.push(publish);
        }
    }
    Ok(settings)
}

fn read_build(name: At<String>, section: &Section) -> Result<Build> {
    let kind = section.choice(
        "type",
        &[("rust", BuildKind::Rust), ("command", BuildKind::Command)],
    )?;
    let kind = section
        .required(kind, "type", "\"rust\"` or `type = \"command\"")?
        .value;
    let targets = section.required(
        section.some_strs("targets")?,
        "targets",
        "[\"x86_64-unknown-linux-gnu\"]",
    )?;
    let targets = targets
        .iter()
        .map(|target| read_target(section, target, kind))
        .collect::<Result<Vec<_>>>()?;
    for (index, target) in targets.iter().enumerate() {
        if targets[..index]
            .iter()
            .any(|other| other.name == target.name)
        {
            return Err(section.error(
                &target.span,
                format!("`targets` lists {} twice", target.name),
                "Remove one of them.",
            ));
        }
    }
    let jobs = section.choice("jobs", &[("target", false), ("runner", true)])?;
    let package = match kind {
        BuildKind::Rust => section.str("package")?,
        BuildKind::Command => None,
    };
    let options = read_build_options(section, kind)?;
    let mut on = Vec::new();
    if let Some(table) = section.table("on")? {
        for (selector, section) in read_on(&table, targets.iter().map(|t| &t.value))? {
            let options = read_build_options(&section, kind)?;
            const SAME: &str = "This is the same for all targets. Move it out of `on`, or write \
                                a second build for the other targets.";
            finish_build(
                &section,
                kind,
                &[
                    ("type", SAME),
                    ("targets", SAME),
                    ("jobs", SAME),
                    ("package", SAME),
                    ("on", SAME),
                ],
            )?;
            on.push((selector, options));
        }
    }
    finish_build(section, kind, &[])?;
    let build = Build {
        package: package.unwrap_or_else(|| name.clone()),
        name,
        kind,
        targets,
        jobs_by_runner: jobs.is_some_and(|v| v.value),
        options,
        on,
    };
    for target in &build.targets {
        check_build(section, &build, target)?;
    }
    Ok(build)
}

fn finish_build(section: &Section, kind: BuildKind, more: &[(&str, &str)]) -> Result<()> {
    const RUST: &str = "It is only for `type = \"rust\"`.";
    const COMMAND: &str = "It is only for `type = \"command\"`. A Rust build needs no command.";
    let mut elsewhere: Vec<(&str, &str)> = match kind {
        BuildKind::Rust => vec![("command", COMMAND), ("files", COMMAND)],
        BuildKind::Command => vec![
            ("package", RUST),
            ("features", RUST),
            ("no_default_features", RUST),
            ("profile", RUST),
            ("tool", RUST),
        ],
    };
    elsewhere.extend(more);
    section.finish(&elsewhere)
}

fn read_target(section: &Section, name: &At<String>, kind: BuildKind) -> Result<At<Target>> {
    let target = Target::parse(name).map_err(|why| {
        section.error(
            &name.span,
            format!("\"{}\" isn't a target: {why}", name.value),
            "Write Rust's name such as \"x86_64-unknown-linux-gnu\", the system and the \
             processor such as \"linux-amd64\", or \"any\".",
        )
    })?;
    if kind == BuildKind::Rust {
        if !target.triple {
            return Err(section.error(
                &name.span,
                format!("cargo doesn't know the target \"{}\"", name.value),
                "A Rust build needs Rust's names, such as \"x86_64-unknown-linux-gnu\". \
                 For other names in the files, set `platforms` in the archive.",
            ));
        }
        if target.arch == "universal" {
            return Err(section.error(
                &name.span,
                "cargo can't build one program for several processors",
                "Use `type = \"command\"` with a script that joins them with `lipo`.",
            ));
        }
    }
    Ok(At::new(target, name.span.clone()))
}

/// Read the keys of `on`. Each has to fit one of the targets.
fn read_on<'a, 't>(
    table: &Section<'a>,
    targets: impl Iterator<Item = &'t Target> + Clone,
) -> Result<Vec<(At<Selector>, Section<'a>)>> {
    table
        .children()?
        .into_iter()
        .map(|(key, section)| {
            let selector = read_selector(table, &key, targets.clone())?;
            Ok((selector, section))
        })
        .collect()
}

fn read_selector<'t>(
    section: &Section,
    key: &At<String>,
    targets: impl Iterator<Item = &'t Target> + Clone,
) -> Result<At<Selector>> {
    let selector = Selector::parse(key);
    if !targets.clone().any(|target| selector.matches(target)) {
        let known: Vec<_> = SELECTORS
            .iter()
            .copied()
            .chain(targets.map(|target| target.name.as_str()))
            .collect();
        return Err(section.error(
            &key.span,
            format!("`{}` fits none of the targets", key.value),
            format!(
                "{}Write {} or one exact target of the build.",
                did_you_mean(key, &known),
                quoted_list(SELECTORS, '`')
            ),
        ));
    }
    Ok(At::new(selector, key.span.clone()))
}

fn read_build_options(section: &Section, kind: BuildKind) -> Result<BuildOptions> {
    let values: Vec<_> = VERSION.iter().chain(BUILD_VALUES).copied().collect();
    let check_values: Vec<_> = VERSION.iter().chain(CHECK_VALUES).copied().collect();
    let mut options = BuildOptions {
        bins: section.strs("bins")?,
        runner: read_runner(section)?,
        before: read_command(section, "before", &values)?,
        env: Vec::new(),
        check: read_command(section, "check", &check_values)?,
        glibc: section.str("glibc")?,
        ..Default::default()
    };
    for bin in options.bins.iter().flatten() {
        check_file_name(section, bin, "a program")?;
        if bin.ends_with(".exe") {
            return Err(section.error(
                &bin.span,
                "`bins` has names without `.exe`",
                format!(
                    "Write \"{}\". Windows gets the ending by itself.",
                    bin.trim_end_matches(".exe")
                ),
            ));
        }
    }
    if let Some(env) = section.table("env")? {
        options.env = env.string_map()?;
        for (name, value) in &options.env {
            check_variable(section, name)?;
            check_text(section, value, &values)?;
        }
    }
    if let Some(glibc) = &options.glibc
        && !matches!(glibc.split('.').collect::<Vec<_>>()[..], [major, minor]
            if [major, minor].iter().all(|n| n.parse::<u16>().is_ok()))
    {
        return Err(section.error(
            &glibc.span,
            format!("\"{}\" isn't a version of glibc", glibc.value),
            "Write it as in \"2.28\".",
        ));
    }
    match kind {
        BuildKind::Rust => {
            options.features = section.strs("features")?.unwrap_or_default();
            options.no_default_features = section.bool("no_default_features")?;
            options.profile = section.str("profile")?;
            options.tool = section.choice(
                "tool",
                &[
                    ("cargo", Tool::Cargo),
                    ("cross", Tool::Cross),
                    ("zigbuild", Tool::Zigbuild),
                ],
            )?;
        }
        BuildKind::Command => {
            options.command = read_command(section, "command", &values)?;
            options.files = section.some_strs("files")?;
            for file in options.files.iter().flatten() {
                check_text(section, file, &values)?;
            }
        }
    }
    Ok(options)
}

impl Build {
    /// The settings for one target: the general ones, and on top the
    /// differences, the most exact one last.
    pub fn for_target(&self, target: &Target) -> BuildOptions {
        let mut merged = self.options.clone();
        for other in matching(&self.on, target) {
            let other = other.clone();
            for (name, value) in other.env {
                merged.env.retain(|(known, _)| known.value != name.value);
                merged.env.push((name, value));
            }
            for feature in other.features {
                if !merged.features.iter().any(|f| f.value == feature.value) {
                    merged.features.push(feature);
                }
            }
            merged.bins = other.bins.or(merged.bins);
            merged.runner = other.runner.or(merged.runner);
            merged.before = other.before.or(merged.before);
            merged.check = other.check.or(merged.check);
            merged.glibc = other.glibc.or(merged.glibc);
            merged.no_default_features = other.no_default_features.or(merged.no_default_features);
            merged.profile = other.profile.or(merged.profile);
            merged.tool = other.tool.or(merged.tool);
            merged.command = other.command.or(merged.command);
            merged.files = other.files.or(merged.files);
        }
        merged
    }

    /// Programs of a build with these settings.
    pub fn bins(&self, options: &BuildOptions) -> Vec<At<String>> {
        match &options.bins {
            Some(bins) => bins.clone(),
            // A build that lists other results may have no program at all.
            None if options.files.is_some() => Vec::new(),
            None => vec![self.name.clone()],
        }
    }
}

impl Archive {
    pub fn for_target(&self, target: &Target) -> ArchiveOptions {
        let mut merged = self.options.clone();
        for other in matching(&self.on, target) {
            let other = other.clone();
            merged.file_name = other.file_name.or(merged.file_name);
            merged.format = other.format.or(merged.format);
            merged.files = other.files.or(merged.files);
            merged.dir = other.dir.or(merged.dir);
            merged.links = other.links.or(merged.links);
        }
        merged
    }
}

fn matching<'a, T>(on: &'a [(At<Selector>, T)], target: &Target) -> Vec<&'a T> {
    let mut matching: Vec<_> = on
        .iter()
        .filter(|(selector, _)| selector.matches(target))
        .collect();
    matching.sort_by_key(|(selector, _)| selector.rank());
    matching.into_iter().map(|(_, options)| options).collect()
}

/// What a build needs once the differences for a target are in.
fn check_build(section: &Section, build: &Build, target: &At<Target>) -> Result<()> {
    let options = build.for_target(target);
    let name = &target.name;
    if options.runner.is_none() && Runner::default_for(target.family).is_none() {
        return Err(section.error(
            &target.span,
            format!("[{}] needs a runner for {name}", section.name),
            "Set `runner`, such as `runner = \"ubuntu-latest\"`. Only Linux, macOS and Windows \
             have a default.",
        ));
    }
    if build.kind == BuildKind::Command && options.command.is_none() {
        return Err(section.error(
            &section.span,
            format!("[{}] has no `command` for {name}", section.name),
            "Add the command that builds one target and puts the results into `{{ out }}`.",
        ));
    }
    if build.bins(&options).is_empty() && options.files.is_none() {
        return Err(section.error(
            &section.span,
            format!("[{}] has no result for {name}", section.name),
            match build.kind {
                BuildKind::Rust => "List at least one program in `bins`.",
                BuildKind::Command => "List its programs in `bins`, or other results in `files`.",
            },
        ));
    }
    if build.bins(&options).is_empty()
        && let Some(check) = &options.check
    {
        return Err(section.error(
            &check.span,
            format!("`check` has no program to try for {name}"),
            "Remove it, or list the programs in `bins`.",
        ));
    }
    if let Some(glibc) = &options.glibc
        && !build
            .targets
            .iter()
            .any(|t| t.family == Family::Linux && t.libc != Some(target::Libc::Musl))
    {
        return Err(section.error(
            &glibc.span,
            "`glibc` has no target that uses it",
            "Only Linux programs that aren't built for musl need glibc. Remove the setting.",
        ));
    }
    Ok(())
}

fn read_runner(section: &Section) -> Result<Option<At<Runner>>> {
    let Some((_, value)) = section.get("runner") else {
        return Ok(None);
    };
    let runner = match value.get_ref() {
        toml::de::DeValue::Array(_) => Runner::Labels(
            section
                .some_strs("runner")?
                .unwrap_or_default()
                .into_iter()
                .map(|label| label.value)
                .collect(),
        ),
        toml::de::DeValue::String(_) => {
            Runner::One(section.str("runner")?.map(|v| v.value).unwrap_or_default())
        }
        _ => {
            return Err(section.wrong_type("runner", "a string or a list of strings", value));
        }
    };
    Ok(Some(At::new(runner, value.span())))
}

fn read_command(
    section: &Section,
    key: &'static str,
    values: &[&str],
) -> Result<Option<At<Command>>> {
    let Some((_, value)) = section.get(key) else {
        return Ok(None);
    };
    read_command_value(section, key, value, values).map(Some)
}

fn read_command_value(
    section: &Section,
    key: &str,
    value: &toml::Spanned<toml::de::DeValue>,
    values: &[&str],
) -> Result<At<Command>> {
    const EXPECTED: &str = "a string or a list of strings";
    let text = |value: &toml::Spanned<toml::de::DeValue>| match value.get_ref().as_str() {
        Some(text) => {
            let text = At::new(text.to_string(), value.span());
            check_text(section, &text, values)?;
            Ok(text.value)
        }
        None => Err(section.wrong_type(key, EXPECTED, value)),
    };
    let command = match value.get_ref() {
        toml::de::DeValue::Array(array) => {
            Command::Program(array.iter().map(text).collect::<Result<_>>()?)
        }
        _ => Command::Shell(text(value)?),
    };
    let empty = match &command {
        Command::Shell(text) => text.trim().is_empty(),
        Command::Program(words) => words.first().is_none_or(|word| word.trim().is_empty()),
    };
    if empty {
        return Err(section.error(
            &value.span(),
            format!("the command `{key}` is empty"),
            "Write a command, or remove the setting.",
        ));
    }
    Ok(At::new(command, value.span()))
}

fn read_archive(name: At<String>, section: &Section) -> Result<Archive> {
    let mut archive = Archive {
        name,
        builds: section.some_strs("builds")?,
        platforms: Vec::new(),
        variant: section.str("variant")?,
        options: read_archive_options(section)?,
        on: Vec::new(),
    };
    if let Some(platforms) = section.table("platforms")? {
        archive.platforms = platforms.string_map()?;
        for (_, spelling) in &archive.platforms {
            check_file_name(section, spelling, "a platform")?;
        }
    }
    if let Some(table) = section.table("on")? {
        for (key, section) in table.children()? {
            // Which targets there are is only known with the builds.
            let selector = At::new(Selector::parse(&key), key.span.clone());
            let options = read_archive_options(&section)?;
            const SAME: &str = "This is the same for all targets. Move it out of `on`.";
            section.finish(&[
                ("builds", SAME),
                ("platforms", SAME),
                ("variant", SAME),
                ("on", SAME),
            ])?;
            archive.on.push((selector, options));
        }
    }
    section.finish(&[])?;
    Ok(archive)
}

fn read_archive_options(section: &Section) -> Result<ArchiveOptions> {
    let values: Vec<_> = VERSION.iter().chain(ARCHIVE_VALUES).copied().collect();
    let options = ArchiveOptions {
        file_name: section.str("name")?,
        format: section.choice("format", FORMATS)?,
        files: read_copies(section, &values)?,
        dir: section.str("dir")?,
        links: match section.table("links")? {
            Some(table) => Some(table.string_map()?),
            None => None,
        },
    };
    if let Some(name) = &options.file_name {
        check_text(section, name, &values)?;
        if let Some((ending, _)) = FORMATS
            .iter()
            .find(|(ending, _)| name.ends_with(&format!(".{ending}")))
        {
            return Err(section.error(
                &name.span,
                "`name` is the file name without the ending",
                format!("Remove `.{ending}`. The ending comes from `format`."),
            ));
        }
    }
    if let Some(dir) = &options.dir {
        check_text(section, dir, &values)?;
        check_path(section, dir)?;
    }
    for (link, _) in options.links.iter().flatten() {
        check_file_name(section, link, "a program")?;
    }
    Ok(options)
}

/// `files` of an archive: paths, or `{ from, to }`.
fn read_copies(section: &Section, values: &[&str]) -> Result<Option<Vec<At<Copy>>>> {
    let Some((_, value)) = section.get("files") else {
        return Ok(None);
    };
    const EXPECTED: &str = "a list of paths or `{ from = \"…\", to = \"…\" }`";
    let Some(array) = value.get_ref().as_array() else {
        return Err(section.wrong_type("files", EXPECTED, value));
    };
    let mut copies = Vec::new();
    for item in array.iter() {
        let (from, to) = if let Some(path) = item.get_ref().as_str() {
            let path = At::new(path.to_string(), item.span());
            (path.clone(), path)
        } else if let Some(table) = section.nested(item) {
            let from = table.str("from")?;
            let to = table.str("to")?;
            table.finish(&[])?;
            match (from, to) {
                (Some(from), Some(to)) => (from, to),
                _ => {
                    return Err(section.error(
                        &item.span(),
                        "a renamed file needs `from` and `to`",
                        "Write `{ from = \"docs/tool.1\", to = \"tool.1\" }`.",
                    ));
                }
            }
        } else {
            return Err(section.wrong_type("files", EXPECTED, item));
        };
        for path in [&from, &to] {
            check_text(section, path, values)?;
            check_path(section, path)?;
            if path.contains('*') {
                return Err(section.error(
                    &path.span,
                    "`files` has no wildcards",
                    "Name each file, or a whole folder.",
                ));
            }
        }
        copies.push(At::new(
            Copy {
                from: from.value,
                to: to.value.trim_end_matches('/').to_string(),
            },
            item.span(),
        ));
    }
    Ok(Some(copies))
}

fn read_generate(name: At<String>, section: &Section) -> Result<Generate> {
    let values: Vec<_> = VERSION.iter().chain(GENERATE_VALUES).copied().collect();
    let archive = section.str("archive")?.unwrap_or_else(|| name.clone());
    let target = section.required(
        section.str("target")?,
        "target",
        "\"x86_64-unknown-linux-gnu\"",
    )?;
    let table = section.required(
        section.table("files")?,
        "files",
        "{ \"tool.bash\" = \"{{ bin }} completion bash\" }",
    )?;
    let mut files = Vec::new();
    for (file, value) in table.entries() {
        check_text(section, &file, &values)?;
        let (run, resource) = match section.nested(value) {
            Some(details) => {
                let run = read_command(&details, "run", &values)?;
                let resource = details.str("resource")?;
                details.finish(&[])?;
                let run = run.ok_or_else(|| {
                    section.error(
                        &value.span(),
                        format!("\"{}\" has no command", file.value),
                        "Add `run = \"…\"`. The file gets what the command prints.",
                    )
                })?;
                (run, resource)
            }
            None => (read_command_value(&table, &file, value, &values)?, None),
        };
        if let Some(resource) = &resource {
            check_resource(section, resource)?;
        }
        files.push(GeneratedFile {
            name: file,
            run,
            resource,
        });
    }
    if files.is_empty() {
        return Err(section.error(
            &section.span,
            format!("[{}] has no files", section.name),
            "List at least one file, or remove the section.",
        ));
    }
    section.finish(&[])?;
    Ok(Generate {
        name,
        archive,
        target,
        files,
    })
}

fn check_resource(section: &Section, resource: &At<String>) -> Result<()> {
    static RESOURCE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^[a-z][a-z0-9-]*(/[A-Za-z0-9._-]+)*(@[a-z0-9_]+(/[a-z0-9_]+)*)?$").unwrap()
    });
    if RESOURCE.is_match(resource) {
        return Ok(());
    }
    Err(section.error(
        &resource.span,
        format!("\"{}\" isn't a packslip resource", resource.value),
        "Write its kind and what it is for, such as \"completion/bash\", \"man\" or \
         \"skill/tool\".",
    ))
}

fn read_sign(name: At<String>, section: &Section) -> Result<Sign> {
    #[derive(Clone, Copy, PartialEq)]
    enum Kind {
        Apple,
        External,
    }
    let kinds = [("apple", Kind::Apple), ("external", Kind::External)];
    let kind = read_type(section, &name, &kinds)?;
    let archives = section.some_strs("archives")?;
    let mut sign = Sign {
        archives,
        on: vec![At::new(Selector::Family(Family::Macos), name.span.clone())],
        kind: SignKind::External,
        name,
    };
    if kind == Kind::Apple {
        let values: Vec<_> = VERSION
            .iter()
            .copied()
            .chain(["name", "bin_name"])
            .collect();
        let identity = section.required(
            section.str("identity")?,
            "identity",
            "\"Developer ID Application: Your Name (TEAMID)\"",
        )?;
        let identifier = section.required(
            section.str("identifier")?,
            "identifier",
            "\"com.example.{{ bin_name }}\"",
        )?;
        check_text(section, &identifier, &values)?;
        let entitlements = section.str("entitlements")?;
        if let Some(path) = &entitlements {
            check_path(section, path)?;
        }
        let notarize = section.bool("notarize")?.is_none_or(|v| v.value);
        if let Some(timeout) = section.str("timeout")? {
            check_time(section, &timeout, "timeout", "smh", "\"30m\"")?;
            if !notarize {
                return Err(section.error(
                    &timeout.span,
                    "`timeout` has no use without `notarize`",
                    "It says how long to wait for Apple's check. Remove one of the two.",
                ));
            }
        }
        section.finish(&[(
            "on",
            "It is only for `type = \"external\"`. Apple's signing covers the macOS programs.",
        )])?;
        sign.kind = SignKind::Apple(Box::new(Apple {
            identity,
            identifier,
            entitlements,
            notarize,
        }));
    } else {
        sign.on = section
            .required(section.some_strs("on")?, "on", "[\"windows\"]")?
            .iter()
            .map(|key| At::new(Selector::parse(key), key.span.clone()))
            .collect();
        const APPLE: &str = "It is only for `type = \"apple\"`. With `external`, a job of your \
                             own signs.";
        section.finish(&[
            ("identity", APPLE),
            ("identifier", APPLE),
            ("entitlements", APPLE),
            ("notarize", APPLE),
            ("timeout", APPLE),
        ])?;
    }
    Ok(sign)
}

/// `type`, which a section with a built-in name has already.
fn read_type<T: std::marker::Copy + PartialEq>(
    section: &Section,
    name: &At<String>,
    kinds: &[(&str, T)],
) -> Result<T> {
    let written = section.choice("type", kinds)?;
    let named = kinds.iter().find(|(kind, _)| *kind == name.value);
    match (written, named) {
        (Some(written), Some((kind, named))) if written.value != *named => Err(section.error(
            &written.span,
            format!("[{}] always has the type \"{kind}\"", section.name),
            "Remove `type`, or give the section another name.",
        )),
        (Some(written), _) => Ok(written.value),
        (None, Some((_, named))) => Ok(*named),
        (None, None) => {
            let names: Vec<_> = kinds.iter().map(|(kind, _)| *kind).collect();
            Err(section.error(
                &section.span,
                format!("[{}] needs `type`", section.name),
                format!(
                    "{}Add `type`, one of {}. Only a section with such a name has its type \
                     already.",
                    did_you_mean(name, &names),
                    quoted_list(&names, '"')
                ),
            ))
        }
    }
}

fn read_notes(section: &Section) -> Result<Notes> {
    let from_file = section
        .choice("source", &[("generate", false), ("file", true)])?
        .is_some_and(|v| v.value);
    let file = section.str("file")?;
    let footer = section.str("footer")?;
    let fallback = section.choice("on_error", &[("fail", false), ("fallback", true)])?;
    for path in [&file, &footer].into_iter().flatten() {
        check_path(section, path)?;
    }
    match &file {
        None if from_file => {
            section.required(None::<()>, "file", "\"NOTES.md\"")?;
        }
        Some(file) if !from_file => {
            return Err(section.error(
                &file.span,
                "`notes.file` isn't used, because the model writes the notes",
                "Add `source = \"file\"`, or remove `file`. Text at the end goes into `footer`.",
            ));
        }
        _ => {}
    }
    if let Some(fallback) = &fallback
        && fallback.value
        && from_file
    {
        return Err(section.error(
            &fallback.span,
            "`on_error` has no use with `source = \"file\"`",
            "It is for a model that can't be reached. Remove it.",
        ));
    }
    section.finish(&[])?;
    Ok(Notes {
        file,
        footer,
        fallback: fallback.is_some_and(|v| v.value),
    })
}

fn read_publish(name: At<String>, section: &Section) -> Result<Publish> {
    let kinds: Vec<_> = PUBLISH_TYPES.iter().map(|kind| (*kind, *kind)).collect();
    let kind = match read_type(section, &name, &kinds)? {
        "github" => PublishKind::GitHub(read_github(section)?),
        "packslip" => PublishKind::Packslip(read_packslip(section)?),
        "crates-io" => PublishKind::Crates(read_crates(section)?),
        "github-action" => PublishKind::Action(read_action(section)?),
        _ => PublishKind::Command(Box::new(read_channel(section)?)),
    };
    section.finish(&[
        (
            "if",
            "Only steps with `type = \"command\"` can have a condition. The others protect the \
             release, and shouldn't be left out by accident.",
        ),
        (
            "when",
            "It is only for `type = \"command\"`. The others have a fixed place in the order.",
        ),
        ("env", "It is only for `type = \"command\"`."),
        ("command", "It is only for `type = \"command\"`."),
        ("check", "It is only for `type = \"command\"`."),
    ])?;
    Ok(Publish { name, kind })
}

fn read_auto(section: &Section, key: &'static str) -> Result<At<Auto>> {
    let Some((_, value)) = section.get(key) else {
        return Ok(At::new(Auto::Auto, section.span.clone()));
    };
    let auto = match (value.get_ref().as_bool(), value.get_ref().as_str()) {
        (Some(fixed), _) => Auto::Fixed(fixed),
        (_, Some("auto")) => Auto::Auto,
        _ => return Err(section.wrong_type(key, "`\"auto\"`, `true` or `false`", value)),
    };
    Ok(At::new(auto, value.span()))
}

fn read_github(section: &Section) -> Result<GitHub> {
    let prerelease = read_auto(section, "prerelease")?;
    let latest = read_auto(section, "latest")?;
    if prerelease.value == Auto::Fixed(true) && latest.value == Auto::Fixed(true) {
        return Err(section.error(
            &latest.span,
            "a pre-release can't be GitHub's latest release",
            "Set only one of `prerelease` and `latest` to `true`.",
        ));
    }
    Ok(GitHub {
        files: section.strs("files")?,
        prerelease: prerelease.value,
        latest: latest.value,
    })
}

fn read_packslip(section: &Section) -> Result<Packslip> {
    let enabled = section.bool("enabled")?.is_none_or(|v| v.value);
    let packslip = Packslip {
        enabled,
        archives: section.some_strs("archives")?,
        resources: match section.table("resources")? {
            Some(table) => table.string_map()?,
            None => Vec::new(),
        },
        require: section.some_strs("require")?.unwrap_or_default(),
        manifest: section.str("manifest")?,
        attest: section.bool("attest")?.is_none_or(|v| v.value),
        signer: section.str("signer")?,
    };
    if !enabled
        && let Some((key, span)) = section
            .keys()
            .find(|(k, _)| !["enabled", "type"].contains(k))
    {
        return Err(section.error(
            span,
            format!("`{key}` has no use, because `enabled = false` turns the packslip off"),
            "Remove one of the two.",
        ));
    }
    if let Some(manifest) = &packslip.manifest {
        check_path(section, manifest)?;
    }
    if let Some(signer) = &packslip.signer {
        let valid = signer.split_once('@').is_some_and(|(file, branch)| {
            file.starts_with(".github/workflows/")
                && (file.ends_with(".yml") || file.ends_with(".yaml"))
                && branch.starts_with("refs/")
        });
        if !valid {
            return Err(section.error(
                &signer.span,
                "`signer` must name the workflow file and the branch",
                "Write for example \".github/workflows/release.yml@refs/heads/main\".",
            ));
        }
    }
    for (name, source) in &packslip.resources {
        check_resource(section, name)?;
        check_text(section, source, VERSION)?;
        let (from, what) = source.split_once(':').unwrap_or_default();
        if !["repo", "archive", "asset", "exec"].contains(&from) || what.is_empty() {
            return Err(section.error(
                &source.span,
                format!("\"{}\" doesn't say where the resource is", source.value),
                "Start with \"repo:\", \"archive:\", \"asset:\" or \"exec:\", such as \
                 \"repo:skills/tool\".",
            ));
        }
    }
    Ok(packslip)
}

fn read_crates(section: &Section) -> Result<Crates> {
    let example = "[\"my-crate\"]";
    let list = section.required(section.get("packages"), "packages", example)?;
    const EXPECTED: &str = "a list of crates";
    let Some(array) = list.1.get_ref().as_array() else {
        return Err(section.wrong_type("packages", EXPECTED, list.1));
    };
    let values: Vec<_> = VERSION
        .iter()
        .copied()
        .filter(|v| !["tag", "commit"].contains(v))
        .chain(["package"])
        .collect();
    let mut packages: Vec<Crate> = Vec::new();
    for item in array.iter() {
        let (names, tag) = if let Some(name) = item.get_ref().as_str() {
            (vec![At::new(name.to_string(), item.span())], None)
        } else if let Some(table) = section.nested(item) {
            let name = table.str("name")?;
            let names = table.some_strs("names")?;
            let tag = table.str("tag")?;
            table.finish(&[])?;
            let names = match (name, names) {
                (Some(name), None) => vec![name],
                (None, Some(names)) => names,
                _ => {
                    return Err(section.error(
                        &item.span(),
                        "a crate needs either `name` or `names`",
                        "Write `{ name = \"my-crate\", tag = \"my-crate-v{{ version }}\" }`.",
                    ));
                }
            };
            (names, tag)
        } else {
            return Err(section.wrong_type("packages", EXPECTED, item));
        };
        if let Some(tag) = &tag {
            check_text(section, tag, &values)?;
            if names.len() > 1 && !tag.contains("package") {
                return Err(section.error(
                    &tag.span,
                    "several crates would get the same tag",
                    "Put the crate's name into it, such as \"{{ package }}-v{{ version }}\".",
                ));
            }
        }
        for name in names {
            if packages.iter().any(|other| other.name.value == name.value) {
                return Err(section.error(
                    &name.span,
                    format!("`packages` lists {} twice", name.value),
                    "Remove one of them.",
                ));
            }
            packages.push(Crate {
                name,
                tag: tag.clone(),
            });
        }
    }
    if packages.is_empty() {
        return Err(section.error(
            &list.1.span(),
            "`packages` is an empty list",
            format!("List at least one crate, such as `packages = {example}`."),
        ));
    }
    let generated = section.some_strs("generated")?.unwrap_or_default();
    for path in &generated {
        check_path(section, path)?;
    }
    Ok(Crates {
        packages,
        generated,
        runner: read_runner(section)?
            .map(|v| v.value)
            .unwrap_or_else(|| Runner::One("ubuntu-latest".into())),
    })
}

fn read_action(section: &Section) -> Result<Action> {
    let actions = section.required(section.some_strs("actions")?, "actions", "[\"action.yml\"]")?;
    for path in &actions {
        check_path(section, path)?;
        if !matches!(path.rsplit('/').next(), Some("action.yml" | "action.yaml")) {
            return Err(section.error(
                &path.span,
                format!("\"{}\" isn't the file of an action", path.value),
                "GitHub only finds actions in files named `action.yml` or `action.yaml`.",
            ));
        }
    }
    let action = Action {
        actions,
        major_tag: section.bool("major_tag")?.is_some_and(|v| v.value),
        checksums: section.str("checksums")?,
        examples: section.some_strs("examples")?.unwrap_or_default(),
    };
    for path in action.checksums.iter().chain(&action.examples) {
        check_path(section, path)?;
    }
    Ok(action)
}

fn read_channel(section: &Section) -> Result<Channel> {
    let values: Vec<_> = VERSION.iter().copied().chain(["name"]).collect();
    let command = read_command(section, "command", &values)?;
    let channel = Channel {
        command: section.required(command, "command", "\"scripts/publish {{ version }}\"")?,
        check: read_command(section, "check", &values)?,
        before: section
            .choice("when", &[("after", false), ("before", true)])?
            .is_some_and(|v| v.value),
        condition: section.str("if")?,
        env: section.strs("env")?.unwrap_or_default(),
        files: section.some_strs("files")?.unwrap_or_default(),
    };
    if let Some(condition) = &channel.condition {
        check_condition(section, condition, VERSION)?;
    }
    for name in &channel.env {
        check_variable(section, name)?;
    }
    Ok(channel)
}

/// A name of an environment variable that isn't one of communique's.
fn check_variable(section: &Section, name: &At<String>) -> Result<()> {
    let valid = !name.is_empty()
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !valid {
        return Err(section.error(
            &name.span,
            format!("\"{}\" can't be the name of a variable", name.value),
            "Use letters, digits and `_`.",
        ));
    }
    if name.starts_with("COMMUNIQUE_") {
        return Err(section.error(
            &name.span,
            format!("communique sets `{}` itself", name.value),
            "Use a name that doesn't start with `COMMUNIQUE_`.",
        ));
    }
    Ok(())
}

fn check_text(section: &Section, text: &At<String>, values: &[&str]) -> Result<()> {
    text::check_template(text, values)
        .map_err(|(message, help)| section.error(&text.span, message, help))
}

fn check_condition(section: &Section, code: &At<String>, values: &[&str]) -> Result<()> {
    text::check_condition(code, values)
        .map_err(|(message, help)| section.error(&code.span, message, help))
}

/// Whether this is a whole number and one of the units, such as `7d`.
pub fn is_time(time: &str, units: &str) -> bool {
    time.strip_suffix(|c: char| units.contains(c))
        .filter(|number| number.bytes().all(|b| b.is_ascii_digit()))
        .is_some_and(|number| number.parse::<u32>().is_ok_and(|n| n > 0))
}

fn check_time(
    section: &Section,
    time: &At<String>,
    key: &str,
    units: &str,
    example: &str,
) -> Result<()> {
    if is_time(time, units) {
        return Ok(());
    }
    let units: Vec<_> = units.split("").filter(|unit| !unit.is_empty()).collect();
    Err(section.error(
        &time.span,
        format!("\"{}\" isn't a time that `{key}` knows", time.value),
        format!(
            "Write a whole number and one of {}, such as {example}.",
            quoted_list(&units, '`')
        ),
    ))
}

/// A path inside of the repository or archive.
fn check_path(section: &Section, path: &At<String>) -> Result<()> {
    let inside = Path::new(&path.value)
        .components()
        .all(|part| matches!(part, Component::Normal(_) | Component::CurDir));
    // Windows' own forms, also when this runs on another system.
    if inside && !path.contains('\\') && !path.contains(':') {
        return Ok(());
    }
    Err(section.error(
        &path.span,
        format!("\"{}\" isn't a path inside of the repository", path.value),
        "Write it from the top of the repository, with `/` and without `..`.",
    ))
}

/// Whether GitHub keeps a file name as it is. It replaces other characters.
pub fn is_file_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.@+".contains(c))
}

fn check_file_name(section: &Section, name: &At<String>, what: &str) -> Result<()> {
    if is_file_name(name) {
        return Ok(());
    }
    Err(section.error(
        &name.span,
        format!("\"{}\" can't be the name of {what}", name.value),
        "Use letters, digits, `-`, `_`, `.`, `@` and `+`.",
    ))
}
