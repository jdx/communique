//! What a review found, in the format of the release site.

use std::fmt::Write as _;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::crates::Package;
use super::text;
use super::verdict::Verdict;
use crate::error::Result;

const MAX_FINDINGS: usize = 500;
const MAX_TEXT: usize = 4000;

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, strum::EnumString, strum::Display,
)]
#[serde(rename_all = "lowercase")]
#[strum(serialize_all = "lowercase", ascii_case_insensitive)]
pub enum Severity {
    High,
    Medium,
    Low,
}

// A model can vary the case even with a lowercase enum in the schema.
impl<'de> Deserialize<'de> for Severity {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Finding {
    pub severity: Severity,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Done,
    Failed,
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub kind: &'static str,
    pub commit: String,
    pub state: State,
    pub summary: String,
    /// What the model thinks of all of it. An older release site refuses it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verdict: Option<Verdict>,
    pub findings: Vec<Finding>,
    pub read: Vec<String>,
    pub unread: Vec<String>,
    /// Dependencies that were read completely.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub packages: Vec<Package>,
}

impl Report {
    /// Puts what matters first, and shortens what is too long to look at.
    pub fn tidy(&mut self) {
        self.findings
            .sort_by(|a, b| (a.severity, &a.path, a.line).cmp(&(b.severity, &b.path, b.line)));
        if self.findings.len() > MAX_FINDINGS {
            let more = self.findings.len() - MAX_FINDINGS;
            self.findings.truncate(MAX_FINDINGS);
            let _ = write!(self.summary, " {more} further findings are left out.");
        }
        for finding in &mut self.findings {
            finding.text = text::visible(finding.text.trim());
            if finding.text.len() > MAX_TEXT {
                finding
                    .text
                    .truncate(finding.text.floor_char_boundary(MAX_TEXT));
                finding.text.push('…');
            }
        }
    }

    fn markdown(&self) -> String {
        let mut out = format!("# Review of {}\n\n{}\n", self.commit, plain(&self.summary));
        if let Some(Verdict { light, text, .. }) = &self.verdict {
            let _ = write!(out, "\n## Verdict\n\n**{light}**: {}\n", plain(text));
        }
        out.push_str("\n## Findings\n\n");
        if self.findings.is_empty() {
            out.push_str("None\n");
        }
        for finding in &self.findings {
            let line = finding.line.map(|l| format!(":{l}")).unwrap_or_default();
            let place = finding.path.as_deref().unwrap_or("no file");
            let _ = writeln!(
                out,
                "- **{}**, {}{line}: {}",
                finding.severity,
                plain(place),
                plain(&finding.text)
            );
        }
        for (title, names) in [("Not read", &self.unread), ("Read", &self.read)] {
            let _ = write!(out, "\n## {title}\n\n");
            if names.is_empty() {
                out.push_str("Nothing\n");
            }
            for name in names {
                let _ = writeln!(out, "- {}", plain(name));
            }
        }
        out
    }

    /// Fails if there is no way to save a report there.
    pub fn check_place(path: &Path) -> Result<()> {
        if path.is_dir() {
            return Err(std::io::Error::from(std::io::ErrorKind::IsADirectory).into());
        }
        tempfile::NamedTempFile::new_in(folder(path))?;
        Ok(())
    }

    /// Writes a file that only its owner can read.
    pub fn save(&self, path: &Path) -> Result<()> {
        let content = if path.extension().is_some_and(|end| end == "md") {
            self.markdown()
        } else {
            format!("{}\n", serde_json::to_string_pretty(self)?)
        };
        let mut file = tempfile::NamedTempFile::new_in(folder(path))?;
        std::io::Write::write_all(&mut file, content.as_bytes())?;
        file.persist(path).map_err(|e| e.error)?;
        Ok(())
    }
}

/// The folder that a file is in.
fn folder(path: &Path) -> &Path {
    match path.parent() {
        Some(folder) if !folder.as_os_str().is_empty() => folder,
        _ => Path::new("."),
    }
}

/// Text from the changes or the model, on one line and without any markup.
fn plain(text: &str) -> String {
    let mut out = String::new();
    for c in text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
    {
        if matches!(
            c,
            '<' | '>' | '[' | ']' | '`' | '*' | '_' | '\\' | '!' | '#' | '|'
        ) {
            out.push('\\');
        }
        out.push(c);
    }
    // Some viewers turn these into links by themselves.
    out.replace("://", ":\u{2060}//")
}

#[cfg(test)]
mod tests {
    use super::super::verdict::Light;
    use super::*;

    fn report() -> Report {
        let finding = |severity, text: &str| Finding {
            severity,
            path: Some("a_b.rs".into()),
            line: Some(3),
            text: text.into(),
        };
        Report {
            kind: "review",
            commit: "1".repeat(40),
            state: State::Done,
            summary: "Read one file.".into(),
            verdict: Some(Verdict {
                light: Light::Yellow,
                text: "Look at *a*.".into(),
                model: "claude-haiku-5-5".into(),
            }),
            findings: vec![
                finding(Severity::Low, "small"),
                finding(Severity::High, "bad\n\n# ![x](https://example.com)\u{202E}"),
            ],
            read: vec!["a_b.rs".into()],
            unread: vec![],
            packages: vec![],
        }
    }

    #[test]
    fn markdown_has_no_markup_from_findings() {
        let mut report = report();
        report.tidy();
        let text = report.markdown();
        assert!(text.contains("- **high**, a\\_b.rs:3: bad \\# \\!\\[x\\](https:\u{2060}//"));
        assert!(text.find("high").unwrap() < text.find("small").unwrap());
        assert!(text.contains("\\<U+202E\\>"));
        assert!(text.contains("## Verdict\n\n**yellow**: Look at \\*a\\*.\n"));
    }

    #[test]
    fn the_file_is_json_and_private() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("report.json");
        report().save(&path).unwrap();
        let value: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(value["state"], "done");
        assert_eq!(value["findings"][0]["severity"], "low");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[test]
    fn too_many_findings_are_counted() {
        let mut report = report();
        report.findings = vec![report.findings[0].clone(); MAX_FINDINGS + 2];
        report.tidy();
        assert_eq!(report.findings.len(), MAX_FINDINGS);
        assert!(report.summary.ends_with("2 further findings are left out."));
    }
}
