//! Turns contents into the text that the model reads.

use std::fmt::Write as _;
use std::process::Command;

use crate::error::{Error, Result};

/// Longer lines are broken, so that a file can be split anywhere.
const MAX_LINE: usize = 4000;

/// The content as text, or nothing if it isn't text.
pub fn decode(bytes: &[u8]) -> Option<String> {
    // Single wrong bytes don't hide a script from the review.
    (!bytes.contains(&0)).then(|| String::from_utf8_lossy(bytes).into_owned())
}

/// Characters that can make text look different from what it is.
fn is_hidden(c: char) -> bool {
    matches!(c,
        '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{200E}' | '\u{200F}' | '\u{061C}'
        | '\u{200B}'..='\u{200D}' | '\u{2060}'..='\u{2064}' | '\u{FEFF}' | '\u{00AD}'
        | '\u{E0000}'..='\u{E007F}')
}

/// Shows control characters and invisible ones by their numbers.
pub fn visible(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if is_hidden(c) || (c.is_control() && !matches!(c, '\n' | '\t')) {
            let _ = write!(out, "<U+{:04X}>", c as u32);
        } else {
            out.push(c);
        }
    }
    out
}

/// A name on one line.
pub fn name(text: &str) -> String {
    visible(text).replace('\n', "<U+000A>").replace('\t', " ")
}

/// Hidden characters in a line that have no ordinary use there.
fn suspicious(line: &str) -> Option<char> {
    let mut before = None;
    let mut chars = line.chars().peekable();
    let mut flag = false;
    while let Some(c) = chars.next() {
        // Emoji and some scripts join letters, and flags are made of tags.
        flag = c == '\u{1F3F4}' || (flag && matches!(c, '\u{E0000}'..='\u{E007F}'));
        let bad = match c {
            '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' => true,
            '\u{E0000}'..='\u{E007F}' => !flag,
            '\u{200B}'..='\u{200D}' | '\u{2060}'..='\u{2064}' => {
                let ascii = |c: Option<&char>| c.is_some_and(char::is_ascii_alphanumeric);
                ascii(before.as_ref()) && ascii(chars.peek())
            }
            _ => false,
        };
        if bad {
            return Some(c);
        }
        before = Some(c);
    }
    None
}

/// What the model reads about one file.
#[derive(Debug, Default, PartialEq)]
pub struct Diff {
    /// Every new line has its number in front.
    pub text: String,
    /// Line of the first added text with a suspicious hidden character.
    pub hidden: Option<(u32, char)>,
    /// How many lines the new content has.
    pub lines: u32,
}

impl Diff {
    fn push(&mut self, mark: char, number: Option<u32>, line: &str) {
        if mark == '+'
            && self.hidden.is_none()
            && let (Some(number), Some(c)) = (number, suspicious(line))
        {
            self.hidden = Some((number, c));
        }
        let line = line.strip_suffix('\r').unwrap_or(line);
        let line = visible(line);
        let number = number.map(|n| n.to_string()).unwrap_or_default();
        let mut rest = line.as_str();
        loop {
            let end = rest.floor_char_boundary(MAX_LINE);
            let _ = writeln!(self.text, "{number:>4} {mark}{}", &rest[..end]);
            rest = &rest[end..];
            if rest.is_empty() {
                break;
            }
        }
    }
}

/// The difference between two contents. Nothing stands for a missing file.
pub fn diff(old: Option<&str>, new: Option<&str>) -> Result<Diff> {
    let mut diff = Diff {
        lines: new.map_or(0, |text| text.lines().count() as u32),
        ..Diff::default()
    };
    let (old, new) = match (old, new) {
        (Some(old), Some(new)) => (old, new),
        (None, Some(new)) => {
            for (line, number) in new.lines().zip(1..) {
                diff.push('+', Some(number), line);
            }
            return Ok(diff);
        }
        (Some(old), None) => {
            old.lines().for_each(|line| diff.push('-', None, line));
            return Ok(diff);
        }
        (None, None) => return Ok(diff),
    };
    if old == new {
        return Ok(diff);
    }
    // In its own folder and without any settings, so that nothing of the
    // reviewed repository decides what is shown.
    let dir = tempfile::tempdir()?;
    std::fs::write(dir.path().join("old"), old)?;
    std::fs::write(dir.path().join("new"), new)?;
    let output = Command::new("git")
        .args([
            "diff",
            "--no-index",
            "--text",
            "--no-color",
            "--no-ext-diff",
        ])
        .args(["--no-textconv", "--no-renames", "--unified=8", "old", "new"])
        .env(
            "GIT_CONFIG_GLOBAL",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
        )
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_ATTR_NOSYSTEM", "1")
        .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .current_dir(&dir)
        .output()
        .map_err(|e| Error::Git(format!("could not run git: {e}")))?;
    let shown = String::from_utf8_lossy(&output.stdout);
    let mut number = 0;
    let mut started = false;
    for line in shown.split_terminator('\n') {
        if line.starts_with("@@ ") {
            // @@ -1,2 +3,4 @@
            number = line
                .split('+')
                .nth(1)
                .and_then(|rest| rest.split([',', ' ']).next())
                .and_then(|n| n.parse().ok())
                .ok_or_else(|| Error::Git("could not read the output of git diff".into()))?;
            if started {
                diff.text.push_str("     …\n");
            }
            started = true;
            continue;
        }
        if !started {
            continue;
        }
        let (mark, rest) = (
            line.chars().next().unwrap_or(' '),
            line.get(1..).unwrap_or(""),
        );
        match mark {
            '-' => diff.push('-', None, rest),
            '\\' => {}
            mark => {
                diff.push(mark, Some(number), rest);
                number += 1;
            }
        }
    }
    if !started {
        return Err(Error::Git(format!(
            "git diff failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(diff)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_lines_have_their_numbers() {
        let old: String = (1..=40).map(|n| format!("line {n}\n")).collect();
        let new = old.replace("line 30\n", "line thirty\nmore\n");
        let diff = diff(Some(&old), Some(&new)).unwrap();
        assert!(
            diff.text
                .contains("  30 +line thirty\n  31 +more\n  32  line 31\n")
        );
        assert!(diff.text.contains("     -line 30\n"));
        assert!(!diff.text.contains("line 2\n"));
        assert_eq!(diff.lines, 41);
    }

    #[test]
    fn a_new_and_a_deleted_file_are_shown_whole() {
        assert_eq!(diff(None, Some("a\nb")).unwrap().text, "   1 +a\n   2 +b\n");
        assert_eq!(diff(Some("a"), None).unwrap().text, "     -a\n");
    }

    #[test]
    fn hidden_characters_are_found_and_shown() {
        let found = diff(None, Some("ok\nif admin\u{202E} {\u{1b}[2K\r x")).unwrap();
        assert_eq!(found.hidden, Some((2, '\u{202E}')));
        assert!(found.text.contains("admin<U+202E> {<U+001B>[2K<U+000D> x"));
        assert_eq!(
            diff(None, Some("a\u{200B}b")).unwrap().hidden,
            Some((1, '\u{200B}'))
        );
        for harmless in [
            "👩\u{200D}🚀",
            "🏴\u{E0067}\u{E0062}\u{E007F}",
            "\u{FEFF}using x;",
            "a\r",
        ] {
            assert_eq!(
                diff(None, Some(harmless)).unwrap().hidden,
                None,
                "{harmless}"
            );
        }
        // Only what is new counts.
        let old = "a\u{200B}b\nc";
        assert_eq!(diff(Some(old), Some("a\u{200B}b\nd")).unwrap().hidden, None);
    }

    #[test]
    fn long_lines_are_broken() {
        let text = diff(None, Some(&"é".repeat(MAX_LINE))).unwrap().text;
        assert!(text.lines().count() > 1);
        assert_eq!(text.matches('é').count(), MAX_LINE);
    }

    #[test]
    fn only_a_nul_byte_makes_it_no_text() {
        assert_eq!(decode(b"a\0b"), None);
        assert_eq!(decode(b"rm \xff").unwrap(), "rm \u{FFFD}");
    }
}
