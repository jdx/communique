//! The plan as text.

use std::fmt::{self, Display, Write};

use super::{FileKind, Phase, Plan, count};
use crate::release::settings::{Command, Tool};
use crate::release::short;

impl Display for Command {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Shell(text) => f.write_str(text.trim()),
            Self::Program(words) => f.write_str(&words.join(" ")),
        }
    }
}

/// Lines with columns that start below each other.
fn table(out: &mut String, rows: &[Vec<String>]) {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    let widths: Vec<_> = (0..columns)
        .map(|column| {
            rows.iter()
                .filter_map(|row| row.get(column))
                .map(|cell| cell.chars().count())
                .max()
                .unwrap_or(0)
        })
        .collect();
    for row in rows {
        let mut line = String::new();
        for (cell, width) in row.iter().zip(&widths) {
            let _ = write!(line, "  {cell:width$}");
        }
        let _ = writeln!(out, "{}", line.trim_end());
    }
}

/// The first few names. The JSON has all of them.
fn some_of(names: &[String]) -> String {
    const SHOWN: usize = 5;
    // "and 1 more" would be as long as the name itself.
    if names.len() <= SHOWN + 1 {
        return names.join(", ");
    }
    let shown = names[..SHOWN].join(", ");
    format!("{shown} and {} more", names.len() - SHOWN)
}

impl Display for Plan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut out = String::new();
        let _ = writeln!(
            out,
            "{} {}{} from {}, tag {}",
            self.project,
            self.version,
            if self.prerelease {
                " (pre-release)"
            } else {
                ""
            },
            short(&self.commit),
            self.tag
        );
        let _ = writeln!(
            out,
            "format {} isn't stable yet and can change in any version",
            self.format
        );

        if let Some(due) = &self.due {
            let rule = match (&due.code, &due.every) {
                (Some(code), _) => format!("if {code}"),
                (None, Some(every)) => format!("at most every {every}"),
                (None, None) => "at any time".into(),
            };
            let _ = write!(out, "scheduled releases: {rule}");
            if !due.types.is_empty() {
                let _ = write!(out, ", with a commit of type {}", due.types.join(" or "));
            }
            let _ = writeln!(out);
        }

        if !self.builds.is_empty() || !self.crates.is_empty() {
            let _ = writeln!(out, "\nBuild ({})", count(self.matrix.include.len(), "job"));
            let mut rows = Vec::new();
            for build in &self.builds {
                let tool = match build.tool {
                    Some(Tool::Cargo) => "cargo",
                    Some(Tool::Cross) => "cross",
                    Some(Tool::Zigbuild) => "zigbuild",
                    None => "command",
                };
                let mut notes = Vec::new();
                if let Some(check) = &build.check {
                    notes.push(match check.runs {
                        Some(true) => "check runs".to_string(),
                        Some(false) => "check can't run here".into(),
                        None => "check runs if the runner can".into(),
                    });
                }
                if let Some(glibc) = &build.glibc {
                    notes.push(format!("glibc {glibc} or older"));
                }
                rows.push(vec![
                    build.build.clone(),
                    build.target.clone(),
                    build.runner.to_string(),
                    tool.into(),
                    notes.join(", "),
                ]);
            }
            table(&mut out, &rows);
        }

        if !self.crates.is_empty() {
            let _ = writeln!(out, "\nCrates ({}, in one job)", self.crates.len());
            let rows: Vec<_> = self
                .crates
                .iter()
                .map(|c| {
                    let version = c.version.clone().unwrap_or_default();
                    let tag = c.tag.as_ref().map(|tag| format!("tag {tag}"));
                    vec![c.name.clone(), version, tag.unwrap_or_default()]
                })
                .collect();
            table(&mut out, &rows);
        }

        if !self.files.is_empty() {
            let _ = writeln!(
                out,
                "\nFiles ({}, {} on GitHub)",
                self.files.len(),
                self.published().len()
            );
            let mut rows = Vec::new();
            for file in &self.files {
                let mut what = match file.kind {
                    FileKind::Archive => some_of(&file.contents),
                    FileKind::Build => format!("from build.{}", file.from),
                    FileKind::Generated => file
                        .command
                        .as_ref()
                        .map(Command::to_string)
                        .unwrap_or_default(),
                    FileKind::Checksums => file.format.unwrap_or_default().to_string(),
                    FileKind::Packslip => {
                        "for installers; `publish.packslip.enabled = false` turns it off".into()
                    }
                };
                if let Some(sign) = &file.signed_by {
                    let _ = write!(what, "; signed by sign.{sign}");
                }
                if !file.published {
                    what.push_str("; not on GitHub");
                }
                rows.push(vec![file.name.clone(), what]);
            }
            table(&mut out, &rows);
        }

        if !self.steps.is_empty() {
            let _ = writeln!(out, "\nOrder");
            let mut public = false;
            let mut rows = Vec::new();
            for (index, step) in self.steps.iter().enumerate() {
                let mut what = step.summary.clone();
                if let Some(command) = &step.command {
                    let _ = write!(what, ": {command}");
                }
                if let Some(condition) = &step.condition {
                    let _ = write!(what, " (if {} is {})", condition.code, condition.result);
                }
                let left_out = step.condition.as_ref().is_some_and(|c| !c.result);
                if step.phase != Phase::Prepare && !public && !left_out {
                    public = true;
                    what.push_str("; can't be taken back from here on");
                }
                rows.push(vec![(index + 1).to_string(), step.name.clone(), what]);
            }
            table(&mut out, &rows);
        }

        if !self.warnings.is_empty() {
            let _ = writeln!(out, "\nWarnings");
            for warning in &self.warnings {
                let _ = writeln!(out, "  {warning}");
            }
        }
        f.write_str(out.trim_end())
    }
}
