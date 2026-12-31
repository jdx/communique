//! Lists of files with their checksums, in the format of `sha256sum`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::error::{Error, Result};

/// Checksums by file name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileList(BTreeMap<String, String>);

impl FileList {
    pub fn parse(text: &str) -> Result<Self> {
        let mut files = BTreeMap::new();
        for line in text.lines().filter(|line| !line.trim().is_empty()) {
            let (sum, name) = line
                .split_once(' ')
                // The second character is a space for text and `*` for binary.
                .and_then(|(sum, rest)| Some((sum, rest.strip_prefix([' ', '*'])?)))
                .filter(|(sum, _)| is_sha256(sum))
                .ok_or_else(|| {
                    Error::Parse(format!(
                        "expected a line like the ones of sha256sum, got '{line}'"
                    ))
                })?;
            check_name(name)?;
            if files
                .insert(name.to_string(), sum.to_ascii_lowercase())
                .is_some()
            {
                return Err(Error::Parse(format!("{name} is listed twice")));
            }
        }
        Ok(Self(files))
    }

    /// Read a list that must name something: an empty one more likely comes
    /// from a mistyped output of an earlier job.
    pub fn read(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .map_err(|err| Error::Config(format!("could not read {}: {err}", path.display())))?;
        let list = Self::parse(&text)?;
        if list.0.is_empty() {
            return Err(Error::Config(format!("{} is empty", path.display())));
        }
        Ok(list)
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.0.get(name).map(String::as_str)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0
            .iter()
            .map(|(name, sum)| (name.as_str(), sum.as_str()))
    }

    /// Add a file that isn't listed yet.
    pub fn add(&mut self, name: &str, sum: String) -> Result<()> {
        check_name(name)?;
        if self.0.insert(name.to_string(), sum).is_some() {
            return Err(Error::Parse(format!("{name} is listed twice")));
        }
        Ok(())
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }
}

/// The same text that `sha256sum` writes.
impl std::fmt::Display for FileList {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let lines: Vec<_> = self
            .iter()
            .map(|(name, sum)| format!("{sum}  {name}"))
            .collect();
        f.write_str(&lines.join("\n"))
    }
}

/// GitHub renames files with other characters, or with a period at either end,
/// when they are uploaded.
fn check_name(name: &str) -> Result<()> {
    let allowed = |b: u8| b.is_ascii_alphanumeric() || b"._-+@".contains(&b);
    if name.is_empty() || name.starts_with('.') || name.ends_with('.') || !name.bytes().all(allowed)
    {
        return Err(Error::Parse(format!(
            "'{name}' can't be the name of a release file. Use letters, digits, '.', '_', '-', \
             '+' and '@', without a folder or a '.' at either end"
        )));
    }
    Ok(())
}

fn is_sha256(sum: &str) -> bool {
    sum.len() == 64 && sum.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// `--files FILE` or `--no-files`. One of them is required, so that a value
/// that got lost can't leave something out.
pub fn list_option(name: &str, path: Option<PathBuf>, none: bool) -> Result<Option<PathBuf>> {
    match (path, none) {
        (Some(path), false) => Ok(Some(path)),
        (None, true) => Ok(None),
        (Some(_), true) => Err(Error::Config(format!(
            "--{name} and --no-{name} can't be used together"
        ))),
        (None, false) => Err(Error::Config(format!(
            "pass --{name} with a file, or --no-{name}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_sha256sum_writes() {
        let sum = sha256(b"abc");
        assert_eq!(
            sum,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let list = FileList::parse(&format!("{sum}  a.tar.gz\n{sum} *b.zip\n\n")).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list.get("b.zip"), Some(sum.as_str()));
        assert_eq!(list.to_string(), format!("{sum}  a.tar.gz\n{sum}  b.zip"));
        // GitHub keeps this name, as releases with Pkl packages show.
        assert!(FileList::parse(&format!("{sum}  hk@2.19.0.zip")).is_ok());

        for bad in [
            format!("{sum}  dist/a"),
            format!("{sum}  .."),
            format!("{sum}  a b"),
            format!("{sum}  .a"),
            format!("{sum}  a.tar.gz."),
            format!("{sum} a"),
            "abc  a".into(),
            format!("{sum}  a\n{sum}  a"),
        ] {
            assert!(FileList::parse(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_missing_list_is_an_error() {
        assert!(list_option("files", None, false).is_err());
        assert!(list_option("files", Some("a".into()), true).is_err());
        assert_eq!(list_option("files", None, true).unwrap(), None);
        let file = tempfile::NamedTempFile::new().unwrap();
        assert!(FileList::read(file.path()).is_err());
    }
}
