//! The files of a release, and what goes into each.

use std::collections::BTreeSet;

use super::{
    FileKind, OUT, PlannedFile, Unit, check_name, count, exe, render, render_command, target_values,
};
use crate::error::Result;
use crate::release::settings::reader::{At, did_you_mean};
use crate::release::settings::target::{Arch, Family, Selector, Target};
use crate::release::settings::text::{self, Values};
use crate::release::settings::{
    Archive, ArchiveOptions, Format, Generate, Packslip, PublishKind, Settings,
};

pub const PACKSLIP: &str = "packslip.sigstore.json";

/// Words for `publish.github.files` that stand for a whole kind.
const KINDS: &[(&str, FileKind)] = &[
    ("archives", FileKind::Archive),
    ("generated", FileKind::Generated),
    ("checksums", FileKind::Checksums),
];

pub struct Files {
    pub files: Vec<PlannedFile>,
    /// Builds, by their index, that go into one archive.
    pub together: Vec<(At<String>, Vec<usize>)>,
    /// What an archive or build is made of, for steps that name it.
    names: Vec<(String, Vec<String>)>,
}

impl Files {
    /// An archive wins over the build with the same name.
    pub fn of(&self, name: &str) -> Option<&Vec<String>> {
        self.names
            .iter()
            .find(|(known, _)| known == name)
            .map(|(_, files)| files)
    }
}

/// An archive for one target.
struct Packed {
    archive: String,
    target: Target,
    file: String,
    builds: Vec<String>,
    programs: Vec<String>,
    variant: Option<At<String>>,
}

pub fn plan(
    settings: &Settings,
    values: &Values,
    units: &[Unit],
    warnings: &mut Vec<String>,
) -> Result<Files> {
    let source = &settings.source;
    let mut planned = Files {
        files: Vec::new(),
        together: Vec::new(),
        names: Vec::new(),
    };
    let archives = with_defaults(settings)?;
    let mut packed = Vec::new();
    for archive in &archives {
        pack(settings, values, units, archive, &mut planned, &mut packed)?;
    }
    for generate in &settings.generates {
        add_generated(settings, values, generate, &archives, &packed, &mut planned)?;
    }
    if let Some(checksums) = &settings.checksums {
        let name = At::new(
            render(source, &checksums.file, values)?,
            checksums.file.span.clone(),
        );
        check_name(source, &name)?;
        planned.files.push(PlannedFile {
            format: Some(if checksums.sha512 { "sha512" } else { "sha256" }),
            ..file(&name, FileKind::Checksums, "checksums")
        });
    }
    for build in &settings.builds {
        let results: Vec<_> = units
            .iter()
            .filter(|unit| unit.build.name == build.name)
            .flat_map(|unit| {
                let programs = unit
                    .programs
                    .iter()
                    .map(|program| format!("{}{}", program.value, unit.exe()));
                programs.chain(unit.files.iter().map(|file| file.value.clone()))
            })
            .collect();
        planned.names.push((build.name.value.clone(), results));
    }

    publish(settings, units, &mut planned)?;
    let used = used_by_commands(settings, &planned)?;
    check_builds_are_used(settings, units, &archives, &planned, &used)?;
    if !settings.publishes.is_empty() {
        for archive in &archives {
            let name = &archive.name.value;
            let published = planned
                .files
                .iter()
                .any(|f| f.kind == FileKind::Archive && f.from == *name && f.published);
            if !published && !used.contains(name) {
                warnings.push(format!(
                    "archive.{name} is packed, but nothing publishes it"
                ));
            }
        }
    }
    sign(settings, &packed, &mut planned)?;
    add_packslip(settings, values, &packed, &mut planned)?;
    check_twice(settings, &planned)?;
    Ok(planned)
}

fn file(name: &str, kind: FileKind, from: &str) -> PlannedFile {
    PlannedFile {
        name: name.to_string(),
        kind,
        from: from.to_string(),
        target: None,
        format: None,
        contents: Vec::new(),
        variant: None,
        command: None,
        resource: None,
        signed_by: None,
        published: false,
    }
}

/// The archives of the file, and one for each build that none of them names.
fn with_defaults(settings: &Settings) -> Result<Vec<Archive>> {
    let mut archives = settings.archives.clone();
    for build in &settings.builds {
        let named = settings
            .archives
            .iter()
            .any(|archive| match &archive.builds {
                Some(builds) => builds.iter().any(|name| name.value == build.name.value),
                None => archive.name.value == build.name.value,
            });
        let has_programs = build
            .targets
            .iter()
            .any(|target| !build.bins(&build.for_target(target)).is_empty());
        if !named && has_programs {
            // `named` leaves only archives of other builds.
            if let Some(archive) = settings
                .archives
                .iter()
                .find(|archive| archive.name.value == build.name.value)
            {
                return Err(settings.source.error(
                    &archive.name.span,
                    format!(
                        "archive.{0} packs other builds, but not the build {0}",
                        build.name.value
                    ),
                    "The archive of a build that isn't in any `builds` gets the build's name. \
                     Add the build to `builds`, or give this archive another name.",
                ));
            }
            archives.push(Archive {
                name: build.name.clone(),
                builds: None,
                platforms: Vec::new(),
                variant: None,
                options: ArchiveOptions::default(),
                on: Vec::new(),
            });
        }
    }
    Ok(archives)
}

fn pack(
    settings: &Settings,
    values: &Values,
    units: &[Unit],
    archive: &Archive,
    planned: &mut Files,
    packed: &mut Vec<Packed>,
) -> Result<()> {
    let source = &settings.source;
    let own_name = [archive.name.clone()];
    let builds = archive.builds.as_deref().unwrap_or(&own_name);
    let known: Vec<_> = settings
        .builds
        .iter()
        .map(|build| build.name.as_str())
        .collect();
    for name in builds {
        if !known.contains(&name.as_str()) {
            return Err(source.error(
                &name.span,
                format!("archive.{} has no build {}", archive.name.value, name.value),
                match archive.builds {
                    Some(_) => {
                        format!("{}Name a section of [build.*].", did_you_mean(name, &known))
                    }
                    None => "Give it the name of a build, or list the builds it packs in `builds`."
                        .into(),
                },
            ));
        }
    }
    let mut targets: Vec<&Target> = Vec::new();
    for unit in units {
        if builds
            .iter()
            .any(|name| name.value == unit.build.name.value)
            && !targets.contains(&&unit.target.value)
        {
            targets.push(&unit.target.value);
        }
    }
    let selectors = archive.on.iter().map(|(selector, _)| selector);
    check_selectors(settings, selectors, &targets, "archive")?;
    for (target, _) in &archive.platforms {
        if !targets.iter().any(|known| known.name == target.value) {
            let names: Vec<_> = targets.iter().map(|target| target.name.as_str()).collect();
            return Err(source.error(
                &target.span,
                format!("`{}` isn't a target of these builds", target.value),
                format!(
                    "{}Remove it, or correct the name.",
                    did_you_mean(target, &names)
                ),
            ));
        }
    }

    let mut names = Vec::new();
    for target in targets {
        let members: Vec<_> = units
            .iter()
            .enumerate()
            .filter(|(_, unit)| {
                unit.target.name == target.name
                    && builds
                        .iter()
                        .any(|name| name.value == unit.build.name.value)
            })
            .collect();
        let options = archive.for_target(target);
        let mut programs: Vec<(String, &str)> = Vec::new();
        for (_, unit) in &members {
            let build = unit.build.name.as_str();
            for program in &unit.programs {
                let program = &program.value;
                if let Some((_, other)) = programs.iter().find(|(name, _)| name == program) {
                    return Err(source.error(
                        &archive.name.span,
                        format!(
                            "archive.{} would get the program {program} twice for {}: from \
                             {other} and {build}",
                            archive.name.value, target.name
                        ),
                        "Remove the target from one of the builds, or pack them separately.",
                    ));
                }
                programs.push((program.clone(), build));
            }
        }
        let programs: Vec<_> = programs.into_iter().map(|(name, _)| name).collect();
        let mut values = target_values(values, &archive.name.value, target);
        match archive
            .platforms
            .iter()
            .find(|(t, _)| t.value == target.name)
        {
            Some((_, spelling)) => values = values.set("platform", &spelling.value),
            None => {
                let file_name = options.file_name.as_ref();
                let dir = options.dir.as_ref();
                if let Some(text) = [file_name, dir]
                    .into_iter()
                    .flatten()
                    .find(|text| text::check_template(text, WITHOUT_PLATFORM).is_err())
                {
                    return Err(source.error(
                        &text.span,
                        format!("`{{{{ platform }}}}` has no value for {}", target.name),
                        format!(
                            "Add it to `platforms`, such as `platforms = {{ \"{}\" = \"…\" }}`.",
                            target.name
                        ),
                    ));
                }
            }
        }
        let format = options.format.as_ref().map_or(
            if target.family == Family::Windows {
                Format::Zip
            } else {
                Format::TarGz
            },
            |format| format.value,
        );
        let contents = contents(
            settings, archive, &options, &members, &programs, target, &values,
        )?;
        if format == Format::Binary && (contents.len() != 1 || programs.is_empty()) {
            let span = options
                .format
                .as_ref()
                .map_or(&archive.name.span, |f| &f.span);
            return Err(source.error(
                span,
                format!(
                    "`format = \"binary\"` is one bare program, but archive.{} has {} for {}",
                    archive.name.value,
                    if programs.is_empty() {
                        "none".into()
                    } else {
                        count(contents.len(), "file")
                    },
                    target.name
                ),
                "Use another format, or a separate archive for the bare program. A build's other \
                 results can be published without an archive: name the build in \
                 `publish.github.files`.",
            ));
        }

        let default = At::new(
            "{{ name }}-{{ target }}".to_string(),
            archive.name.span.clone(),
        );
        let template = options.file_name.as_ref().unwrap_or(&default);
        let ending = match format {
            Format::Binary => exe(target).to_string(),
            other => format!(".{}", other.name()),
        };
        let name = At::new(
            render(source, template, &values)? + &ending,
            template.span.clone(),
        );
        check_name(source, &name)?;
        names.push(name.value.clone());
        planned.files.push(PlannedFile {
            target: Some(target.name.clone()),
            format: Some(format.name()),
            contents,
            variant: archive.variant.as_ref().map(|v| v.value.clone()),
            ..file(&name, FileKind::Archive, &archive.name.value)
        });
        packed.push(Packed {
            archive: archive.name.value.clone(),
            target: target.clone(),
            file: name.value,
            builds: members
                .iter()
                .map(|(_, unit)| unit.build.name.value.clone())
                .collect(),
            programs,
            variant: archive.variant.clone(),
        });
        planned.together.push((
            archive.name.clone(),
            members.iter().map(|(index, _)| *index).collect(),
        ));
    }
    planned.names.push((archive.name.value.clone(), names));
    Ok(())
}

const WITHOUT_PLATFORM: &[&str] = &[
    "version",
    "major",
    "minor",
    "patch",
    "prerelease",
    "tag",
    "commit",
    "name",
    "target",
    "os",
    "arch",
];

/// Paths inside of the archive: the programs first, then what was added.
fn contents(
    settings: &Settings,
    archive: &Archive,
    options: &ArchiveOptions,
    members: &[(usize, &Unit)],
    programs: &[String],
    target: &Target,
    values: &Values,
) -> Result<Vec<String>> {
    let source = &settings.source;
    let mut paths: Vec<At<String>> = programs
        .iter()
        .map(|program| {
            At::new(
                format!("{program}{}", exe(target)),
                archive.name.span.clone(),
            )
        })
        .collect();
    for (link, program) in options.links.iter().flatten() {
        if !programs.contains(&program.value) {
            let known: Vec<_> = programs.iter().map(String::as_str).collect();
            return Err(source.error(
                &program.span,
                format!(
                    "`links` names the program {}, which archive.{} doesn't have for {}",
                    program.value, archive.name.value, target.name
                ),
                format!(
                    "{}Write `{{ new-name = \"program\" }}`.",
                    did_you_mean(program, &known)
                ),
            ));
        }
        paths.push(At::new(
            format!("{}{}", link.value, exe(target)),
            link.span.clone(),
        ));
    }
    for (_, unit) in members {
        paths.extend(unit.files.iter().cloned());
    }
    for copy in options.files.iter().flatten() {
        let to = At::new(copy.to.clone(), copy.span.clone());
        paths.push(At::new(render(source, &to, values)?, copy.span.clone()));
    }
    for path in &mut paths {
        path.value = text::plain_path(&path.value);
        if path.value.is_empty() {
            return Err(source.error(
                &path.span,
                format!(
                    "a file in archive.{} has no name for {}",
                    archive.name.value, target.name
                ),
                "Write the file's name in the archive.",
            ));
        }
    }
    let mut seen = BTreeSet::new();
    for path in &paths {
        if !seen.insert(path.value.as_str()) {
            return Err(source.error(
                &path.span,
                format!(
                    "archive.{} would get {} twice for {}",
                    archive.name.value, path.value, target.name
                ),
                "Remove one, or rename a file with `{ from = \"…\", to = \"…\" }`.",
            ));
        }
    }
    let dir = match &options.dir {
        // A bare program isn't in any folder.
        Some(_)
            if options
                .format
                .as_ref()
                .is_some_and(|f| f.value == Format::Binary) =>
        {
            String::new()
        }
        Some(dir) => text::plain_path(&render(source, dir, values)?),
        None => String::new(),
    };
    let dir = if dir.is_empty() { dir } else { dir + "/" };
    Ok(paths
        .into_iter()
        .map(|path| format!("{dir}{}", path.value))
        .collect())
}

/// Each selector has to fit one of the targets.
fn check_selectors<'a>(
    settings: &Settings,
    selectors: impl Iterator<Item = &'a At<Selector>>,
    targets: &[&Target],
    what: &str,
) -> Result<()> {
    for selector in selectors {
        if !targets.iter().any(|target| selector.matches(target)) {
            let mut known: Vec<_> = targets.iter().map(|target| target.name.as_str()).collect();
            known.extend(crate::release::settings::target::SELECTORS);
            let written = settings.source.text.get(selector.span.clone());
            return Err(settings.source.error(
                &selector.span,
                format!(
                    "{} fits none of the {what}'s targets",
                    written.unwrap_or("this")
                ),
                format!(
                    "{}Remove it, or correct the name.",
                    did_you_mean(written.unwrap_or_default().trim_matches('"'), &known)
                ),
            ));
        }
    }
    Ok(())
}

fn add_generated(
    settings: &Settings,
    values: &Values,
    generate: &Generate,
    archives: &[Archive],
    packed: &[Packed],
    planned: &mut Files,
) -> Result<()> {
    let source = &settings.source;
    let names: Vec<_> = archives.iter().map(|a| a.name.as_str()).collect();
    if !names.contains(&generate.archive.as_str()) {
        return Err(source.error(
            &generate.archive.span,
            format!(
                "generate.{} needs the archive {}, which doesn't exist",
                generate.name.value, generate.archive.value
            ),
            format!(
                "{}Set `archive` to the one whose program it runs.",
                did_you_mean(&generate.archive, &names)
            ),
        ));
    }
    let of_archive: Vec<_> = packed
        .iter()
        .filter(|packed| packed.archive == generate.archive.value)
        .collect();
    let Some(from) = of_archive
        .iter()
        .find(|packed| packed.target.name == generate.target.value)
    else {
        let targets: Vec<_> = of_archive.iter().map(|p| p.target.name.as_str()).collect();
        return Err(source.error(
            &generate.target.span,
            format!(
                "archive.{} has no target \"{}\"",
                generate.archive.value, generate.target.value
            ),
            format!(
                "{}Name one of the archive's targets.",
                did_you_mean(&generate.target, &targets)
            ),
        ));
    };
    let runs = match from.target.family {
        Family::Any => true,
        Family::Linux => from.target.cpu == Arch::X86_64,
        _ => false,
    };
    if !runs {
        return Err(source.error(
            &generate.target.span,
            format!("a {} program can't run there", from.target.name),
            "The files are generated on a normal Linux runner. Name an x86_64 Linux target.",
        ));
    }
    // The program named like the section, or the first one.
    let Some(program) = from
        .programs
        .iter()
        .find(|program| **program == generate.name.value)
        .or(from.programs.first())
    else {
        return Err(source.error(
            &generate.archive.span,
            format!("archive.{} has no program to run", generate.archive.value),
            "Name an archive with a program.",
        ));
    };
    let values = target_values(values, &generate.name.value, &from.target)
        .set("bin", format!("{OUT}/{program}"))
        .set("bin_name", program);
    for generated in &generate.files {
        let name = At::new(
            render(source, &generated.name, &values)?,
            generated.name.span.clone(),
        );
        check_name(source, &name)?;
        planned.files.push(PlannedFile {
            target: Some(from.target.name.clone()),
            command: Some(render_command(source, &generated.run, &values)?),
            resource: generated.resource.as_ref().map(|r| r.value.clone()),
            ..file(&name, FileKind::Generated, &generate.name.value)
        });
    }
    Ok(())
}

/// Mark what goes to GitHub, and add the results of builds that are published
/// as they are.
fn publish(settings: &Settings, units: &[Unit], planned: &mut Files) -> Result<()> {
    let source = &settings.source;
    let github = settings.publishes.iter().find_map(|p| match &p.kind {
        PublishKind::GitHub(github) => Some(github),
        _ => None,
    });
    let Some(github) = github else {
        return Ok(());
    };
    let Some(wanted) = &github.files else {
        for file in &mut planned.files {
            file.published = true;
        }
        return Ok(());
    };
    for name in wanted {
        let kind = KINDS.iter().find(|(word, _)| *word == name.value);
        let mut found = false;
        for file in &mut planned.files {
            let fits = match kind {
                Some((_, kind)) => file.kind == *kind,
                None => {
                    file.name == name.value
                        || file.kind == FileKind::Archive && file.from == name.value
                }
            };
            if fits {
                file.published = true;
                found = true;
            }
        }
        // A build's own files, such as a library: all of them, or one by its
        // name. An archive with the same name as the build comes first.
        if !found && kind.is_none() {
            for unit in units {
                let whole = unit.build.name.value == name.value;
                for result in &unit.files {
                    if !whole && result.value != name.value {
                        continue;
                    }
                    found = true;
                    let target = Some(&unit.target.name);
                    // Named by itself before.
                    if planned.files.iter().any(|file| {
                        file.kind == FileKind::Build
                            && file.name == result.value
                            && file.from == unit.build.name.value
                            && file.target.as_ref() == target
                    }) {
                        continue;
                    }
                    planned.files.push(PlannedFile {
                        target: Some(unit.target.name.clone()),
                        published: true,
                        ..file(result, FileKind::Build, &unit.build.name.value)
                    });
                }
            }
        }
        if !found {
            let known: Vec<_> = KINDS
                .iter()
                .map(|(word, _)| *word)
                .chain(planned.files.iter().map(|file| file.name.as_str()))
                .chain(planned.names.iter().map(|(name, _)| name.as_str()))
                .collect();
            return Err(source.error(
                &name.span,
                format!("the release has no file \"{}\"", name.value),
                format!(
                    "{}Write \"archives\", \"generated\", \"checksums\", or the name of an \
                     archive, of a build with `files`, or of one file.",
                    did_you_mean(name, &known)
                ),
            ));
        }
    }
    Ok(())
}

/// Archives and builds that a command gets.
fn used_by_commands(settings: &Settings, planned: &Files) -> Result<BTreeSet<String>> {
    let mut used = BTreeSet::new();
    for publish in &settings.publishes {
        let PublishKind::Command(channel) = &publish.kind else {
            continue;
        };
        for name in &channel.files {
            if planned.of(name).is_none() {
                let known: Vec<_> = planned.names.iter().map(|(n, _)| n.as_str()).collect();
                return Err(settings.source.error(
                    &name.span,
                    format!(
                        "publish.{} needs \"{}\", which is neither an archive nor a build",
                        publish.name.value, name.value
                    ),
                    format!("{}Name a section, not a file.", did_you_mean(name, &known)),
                ));
            }
            used.insert(name.value.clone());
        }
    }
    Ok(used)
}

fn check_builds_are_used(
    settings: &Settings,
    units: &[Unit],
    archives: &[Archive],
    planned: &Files,
    used: &BTreeSet<String>,
) -> Result<()> {
    for build in &settings.builds {
        let name = &build.name.value;
        let mut own = units.iter().filter(|unit| unit.build.name.value == *name);
        let published = planned
            .files
            .iter()
            .any(|file| file.kind == FileKind::Build && file.from == *name);
        let in_archive = archives.iter().any(|archive| match &archive.builds {
            Some(builds) => builds.iter().any(|b| b.value == *name),
            None => archive.name.value == *name,
        });
        if own.all(|unit| unit.programs.is_empty())
            && !in_archive
            && !used.contains(name)
            && !published
        {
            return Err(settings.source.error(
                &build.name.span,
                format!("nothing uses the results of build.{name}"),
                format!(
                    "Name \"{name}\" in `files` of a publishing step or in `builds` of an \
                     archive, or remove the build."
                ),
            ));
        }
    }
    Ok(())
}

fn sign(settings: &Settings, packed: &[Packed], planned: &mut Files) -> Result<()> {
    let source = &settings.source;
    let known: BTreeSet<_> = packed.iter().map(|p| p.archive.as_str()).collect();
    let known: Vec<_> = known.into_iter().collect();
    for sign in &settings.signs {
        check_archives(settings, sign.archives.as_deref(), &known)?;
        let candidates: Vec<_> = packed
            .iter()
            .filter(|packed| match &sign.archives {
                Some(archives) => archives.iter().any(|name| name.value == packed.archive),
                None => true,
            })
            .collect();
        let targets: Vec<_> = candidates.iter().map(|packed| &packed.target).collect();
        check_selectors(settings, sign.on.iter(), &targets, "archive")?;
        for packed in candidates {
            if !sign.on.iter().any(|on| on.matches(&packed.target)) {
                continue;
            }
            let file = planned
                .files
                .iter_mut()
                .find(|file| file.name == packed.file)
                .expect("every packed archive is a file");
            if let Some(other) = &file.signed_by {
                return Err(source.error(
                    &sign.name.span,
                    format!(
                        "sign.{other} and sign.{} both sign {}",
                        sign.name.value, file.name
                    ),
                    "Limit one of them with `archives` or `on`.",
                ));
            }
            file.signed_by = Some(sign.name.value.clone());
        }
    }
    Ok(())
}

fn check_archives(settings: &Settings, names: Option<&[At<String>]>, known: &[&str]) -> Result<()> {
    for name in names.into_iter().flatten() {
        if !known.contains(&name.as_str()) {
            return Err(settings.source.error(
                &name.span,
                format!("there is no archive {}", name.value),
                format!("{}Name a section, not a file.", did_you_mean(name, known)),
            ));
        }
    }
    Ok(())
}

fn add_packslip(
    settings: &Settings,
    values: &Values,
    packed: &[Packed],
    planned: &mut Files,
) -> Result<()> {
    let source = &settings.source;
    let section = settings.publishes.iter().find_map(|p| match &p.kind {
        PublishKind::Packslip(packslip) => Some((&p.name, packslip)),
        _ => None,
    });
    let default = Packslip::default();
    let packslip = section.map_or(&default, |(_, packslip)| packslip);
    if !packslip.enabled {
        return Ok(());
    }
    let published: Vec<_> = packed
        .iter()
        .filter(|packed| {
            planned
                .files
                .iter()
                .any(|file| file.published && file.name == packed.file)
        })
        .collect();
    if published.is_empty() {
        return match section {
            Some((name, _)) => Err(source.error(
                &name.span,
                "the packslip has nothing to describe",
                "It lists the archives of a GitHub release. Add [publish.github] and a build, or \
                 remove the section.",
            )),
            None => Ok(()),
        };
    }
    let names: Vec<_> = published.iter().map(|p| p.archive.as_str()).collect();
    check_archives(settings, packslip.archives.as_deref(), &names)?;
    let described: Vec<_> = published
        .iter()
        .filter(|packed| match &packslip.archives {
            Some(archives) => archives.iter().any(|name| name.value == packed.archive),
            None => true,
        })
        .collect();
    for (index, a) in described.iter().enumerate() {
        for b in &described[index + 1..] {
            let same_program = a
                .programs
                .iter()
                .any(|program| b.programs.contains(program));
            let variant = |p: &Packed| p.variant.as_ref().map(|v| v.value.clone());
            if a.target.name == b.target.name
                && a.builds != b.builds
                && same_program
                && variant(a) == variant(b)
            {
                let section = settings
                    .archives
                    .iter()
                    .find(|archive| archive.name.value == b.archive)
                    .map(|archive| &archive.name)
                    .or(settings
                        .builds
                        .iter()
                        .find(|build| build.name.value == b.archive)
                        .map(|build| &build.name))
                    .expect("an archive comes from a section");
                return Err(source.error(
                    &section.span,
                    format!(
                        "archive.{} and archive.{} hold different builds of the same program for \
                         {}",
                        a.archive, b.archive, a.target.name
                    ),
                    format!(
                        "An installer can't tell them apart. Mark the special one, such as \
                         `variant = \"lite\"` in [archive.{}].",
                        b.archive
                    ),
                ));
            }
        }
    }
    let mut resources = BTreeSet::new();
    for file in planned.files.iter().filter(|file| file.published) {
        if let Some(resource) = &file.resource
            && !resources.insert(resource.clone())
        {
            return Err(source.error(
                &name_span(settings, file),
                format!("the packslip would list {resource} twice"),
                format!("{} and another file have the same `resource`.", file.name),
            ));
        }
    }
    for (name, from) in &packslip.resources {
        if !resources.insert(name.value.clone()) {
            return Err(source.error(
                &name.span,
                format!("the packslip would list {} twice", name.value),
                "A generated file has the same `resource`. Remove one of them.",
            ));
        }
        if let Some(asset) = render(source, from, values)?.strip_prefix("asset:")
            && !planned
                .files
                .iter()
                .any(|file| file.published && file.name == asset)
        {
            let known: Vec<_> = planned.files.iter().map(|f| f.name.as_str()).collect();
            return Err(source.error(
                &from.span,
                format!("the release has no file \"{asset}\""),
                format!(
                    "{}`asset:` needs the name of a published file.",
                    did_you_mean(asset, &known)
                ),
            ));
        }
    }
    planned.files.push(PlannedFile {
        published: true,
        ..file(PACKSLIP, FileKind::Packslip, "publish.packslip")
    });
    Ok(())
}

/// GitHub can't store two files with one name, and neither can a folder on
/// Windows or macOS when only the case differs.
fn check_twice(settings: &Settings, planned: &Files) -> Result<()> {
    let mut seen: Vec<(String, &PlannedFile)> = Vec::new();
    for file in &planned.files {
        let key = file.name.to_lowercase();
        if let Some((_, other)) = seen.iter().find(|(name, _)| *name == key) {
            let describe = |file: &PlannedFile| match &file.target {
                Some(target) => format!("{} for {target}", file.from),
                None => file.from.clone(),
            };
            let span = name_span(settings, file);
            return Err(settings.source.error(
                &span,
                format!(
                    "two files would be called {}: from {} and from {}",
                    file.name,
                    describe(other),
                    describe(file)
                ),
                "Put what differs into the name, such as `{{ target }}`.",
            ));
        }
        seen.push((key, file));
    }
    Ok(())
}

/// The setting that a file's name comes from.
fn name_span(settings: &Settings, file: &PlannedFile) -> std::ops::Range<usize> {
    let archive = settings.archives.iter().find(|a| a.name.value == file.from);
    let build = settings.builds.iter().find(|b| b.name.value == file.from);
    let generate = settings
        .generates
        .iter()
        .find(|g| g.name.value == file.from);
    match file.kind {
        FileKind::Archive => archive
            .map(|a| {
                let name = a.options.file_name.as_ref();
                name.map_or(a.name.span.clone(), |name| name.span.clone())
            })
            .or(build.map(|b| b.name.span.clone())),
        FileKind::Generated => generate.map(|g| g.name.span.clone()),
        FileKind::Checksums => settings.checksums.as_ref().map(|c| c.file.span.clone()),
        FileKind::Build => build.map(|b| b.name.span.clone()),
        FileKind::Packslip => None,
    }
    .unwrap_or(0..0)
}
