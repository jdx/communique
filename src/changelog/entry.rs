//! The `## Changelog` section of a pull request description.
//!
//! GitHub copies the description into the squash commit. It wraps the text at 72
//! characters there, and the wrapped lines lose their indentation. So a section
//! has to mean the same in both forms, and whatever would change its meaning is a
//! problem in the description.

use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;
use strum::{Display, EnumIter, EnumString, IntoEnumIterator};

/// What a reader wants to know first about a change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Display, EnumString, EnumIter)]
#[serde(rename_all = "lowercase")]
#[strum(ascii_case_insensitive)]
pub enum Kind {
    Breaking,
    Removed,
    Security,
    Added,
    Changed,
    Deprecated,
    Fixed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Entry {
    pub kind: Kind,
    pub experimental: bool,
    pub text: String,
    /// What users have to do, as Markdown.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upgrade: Option<String>,
    /// The pull request that announced this removal.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub announced_in: Option<u64>,
    /// Version or date from which a deprecated thing may be gone.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub removal: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub package: Option<String>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Section {
    pub entries: Vec<Entry>,
    /// Unreleased pull requests that this one belongs to.
    pub part_of: Vec<u64>,
    /// The author says that users don't notice the change.
    pub none: bool,
}

/// The lines of a section, as people write them.
impl std::fmt::Display for Section {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.none {
            writeln!(f, "None")?;
        }
        // Next to entries, it has to be a list item.
        let bullet = if self.entries.is_empty() && self.part_of.len() < 2 {
            ""
        } else {
            "- "
        };
        for number in &self.part_of {
            writeln!(f, "{bullet}Part of #{number}")?;
        }
        for entry in &self.entries {
            write!(f, "{entry}")?;
        }
        Ok(())
    }
}

impl std::fmt::Display for Entry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "- {}", self.kind)?;
        if self.experimental {
            write!(f, " (experimental)")?;
        }
        if let Some(number) = self.announced_in {
            write!(f, " #{number}")?;
        }
        writeln!(f, ": {}", self.text)?;
        if let Some(removal) = &self.removal {
            writeln!(f, "  Removal: {removal}")?;
        }
        if let Some(package) = &self.package {
            writeln!(f, "  Package: {package}")?;
        }
        // It comes last, because a code block can follow it.
        if let Some(upgrade) = &self.upgrade {
            let (text, code) = split_code(upgrade);
            writeln!(f, "{}", format!("  Upgrade: {text}").trim_end())?;
            if !code.is_empty() {
                writeln!(f)?;
                for line in code.lines() {
                    writeln!(f, "{}", format!("  {line}").trim_end())?;
                }
                writeln!(f)?;
            }
        }
        Ok(())
    }
}

/// Split what users have to do into the text and the code block after it.
pub fn split_code(upgrade: &str) -> (&str, &str) {
    if upgrade.starts_with("```") || upgrade.starts_with("~~~") {
        ("", upgrade)
    } else {
        upgrade.split_once("\n\n").unwrap_or((upgrade, ""))
    }
}

/// Where the text comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Description,
    /// A squash commit. Its lines are wrapped, so one that starts with a dash can
    /// be the middle of a sentence.
    Commit,
    /// A file that only has entries. Nothing wraps it.
    File,
}

/// Read a file with entries. The heading of the section can be there, but isn't needed.
pub fn parse_file(text: &str) -> Result<Section, Vec<String>> {
    let has_heading = scan(text).iter().any(Line::is_changelog_heading);
    let text = if has_heading {
        text.into()
    } else {
        format!("## Changelog\n\n{text}")
    };
    Ok(parse(&text, Source::File)?.unwrap_or_default())
}

/// Read the section, or `None` if there isn't one. The error lists everything
/// that is wrong with it.
pub fn parse(text: &str, source: Source) -> Result<Option<Section>, Vec<String>> {
    let lines = scan(text);
    let mut starts = lines
        .iter()
        .enumerate()
        .filter(|(_, line)| line.is_changelog_heading())
        .map(|(i, _)| i + 1);
    let Some(start) = starts.next() else {
        return Ok(None);
    };
    let mut problems = Vec::new();
    if starts.next().is_some() {
        problems.push("There is more than one `## Changelog` section. Keep one.".into());
    }
    let items = items(&lines[start..], source, &mut problems);
    let mut section = Section::default();
    let count = items.len();
    for item in items {
        match item.parse(source) {
            Ok(Parsed::Entry(entry)) => section.entries.push(entry),
            Ok(Parsed::PartOf(number)) => section.part_of.push(number),
            Ok(Parsed::None) => section.none = true,
            Err(mut found) => problems.append(&mut found),
        }
    }
    if source == Source::Description {
        let around = lines.iter().enumerate().filter(|(i, line)| {
            // Problems of the entries themselves are already known.
            line.class == Class::Text && (i + 1 < start || (i + 1 > start && problems.is_empty()))
        });
        let hiding = around
            .filter_map(|(i, line)| hiding_line(line.text, lines[..start - 1].get(i + 1..)))
            .next();
        if let Some(line) = hiding {
            problems.push(format!(
                "GitHub wraps the text in the commit, and a line that starts with `{}` would hide \
                 the `## Changelog` section or start another one. Use other words, or put it in \
                 backticks.",
                shorten(&line).replace('`', "")
            ));
        }
    }
    if count == 0 && problems.is_empty() {
        problems.push(
            match source {
                Source::File => "It has no entry.",
                _ => "The `## Changelog` section is empty.",
            }
            .into(),
        );
    }
    if section.none && count > 1 {
        problems.push("`None` can't stand next to other entries.".into());
    }
    if problems.is_empty() {
        Ok(Some(section))
    } else {
        Err(problems)
    }
}

/// The text outside of code blocks, HTML comments and the section itself.
pub fn prose(text: &str) -> String {
    let mut inside = false;
    let mut prose = String::new();
    for line in scan(text) {
        if line.is_changelog_heading() {
            inside = true;
        } else if line.is_heading() {
            inside = false;
        }
        if !inside && line.class == Class::Text {
            prose.push_str(line.text);
            prose.push('\n');
        }
    }
    prose
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    Text,
    /// The first line of a code block.
    Fence,
    Code,
    Comment,
}

#[derive(Debug, Clone, Copy)]
struct Line<'a> {
    text: &'a str,
    class: Class,
}

/// Tell text from code blocks and comments, whose content has no meaning here.
fn scan(text: &str) -> Vec<Line<'_>> {
    let mut fence: Option<(char, usize)> = None;
    let mut comment = false;
    text.lines()
        .map(|text| {
            let trimmed = text.trim();
            let marker = trimmed.chars().next().filter(|c| matches!(c, '`' | '~'));
            let length = marker.map_or(0, |m| trimmed.chars().take_while(|c| *c == m).count());
            let class = if let Some((open, opened)) = fence {
                if marker == Some(open) && length >= opened && length == trimmed.chars().count() {
                    fence = None;
                }
                Class::Code
            } else if comment
                || trimmed.starts_with("<!--")
                || (starts_html(trimmed) && opens_comment(trimmed, false))
            {
                comment = opens_comment(trimmed, comment);
                Class::Comment
            } else if length >= 3 && !(marker == Some('`') && trimmed[length..].contains('`')) {
                fence = marker.map(|m| (m, length));
                Class::Fence
            } else {
                Class::Text
            };
            Line { text, class }
        })
        .collect()
}

/// The start of a comment, or a whole tag, whose attributes can contain anything.
static COMMENT_OR_TAG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"<!--|</?[A-Za-z](?:[^"'>]|"[^"]*"|'[^']*')*>?"#).unwrap());

/// Whether a comment is still open after this line.
fn opens_comment(line: &str, open: bool) -> bool {
    let mut rest = line;
    let mut open = open;
    loop {
        if open {
            let Some(end) = rest.find("-->") else {
                return true;
            };
            rest = &rest[end + 3..];
            open = false;
        } else {
            let Some(found) = COMMENT_OR_TAG.find(rest) else {
                return false;
            };
            open = found.as_str() == "<!--";
            // `<!-->` is a whole comment.
            rest = &rest[if open { found.start() + 2 } else { found.end() }..];
        }
    }
}

/// The tags that start a block of HTML in CommonMark, where nothing is Markdown.
static HTML_BLOCK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?ix)^</?(?:address|article|aside|base|basefont|blockquote|body|caption|center|col
        |colgroup|dd|details|dialog|dir|div|dl|dt|fieldset|figcaption|figure|footer|form|frame
        |frameset|h[1-6]|head|header|hr|html|iframe|legend|li|link|main|menu|menuitem|nav
        |noframes|ol|optgroup|option|p|param|pre|script|search|section|style|summary|table
        |tbody|td|textarea|tfoot|th|thead|title|tr|track|ul)(?:\s|/?>|$)",
    )
    .unwrap()
});

/// Whether a line starts a block of HTML. Other text is a paragraph, even after a tag
/// such as `<span>`. A heading ends it, so a comment that starts there can't hide one.
fn starts_html(line: &str) -> bool {
    HTML_BLOCK.is_match(line)
}

impl<'a> Line<'a> {
    fn indent(&self) -> usize {
        self.text.len() - self.text.trim_start().len()
    }

    fn is_heading(&self) -> bool {
        self.indent() < 4 && self.has_heading_marks()
    }

    /// Whether this is a heading once its indentation is gone.
    fn has_heading_marks(&self) -> bool {
        let text = self.text.trim_start();
        let level = text.chars().take_while(|c| *c == '#').count();
        self.class == Class::Text
            && (1..=6).contains(&level)
            && text[level..].chars().next().is_none_or(char::is_whitespace)
    }

    fn is_changelog_heading(&self) -> bool {
        self.is_heading()
            && self
                .text
                .trim()
                .strip_prefix("## ")
                .is_some_and(|t| t.trim().eq_ignore_ascii_case("changelog"))
    }

    /// A horizontal line, as GitHub puts between a description and its trailers.
    fn is_rule(&self) -> bool {
        let mut marks = self.text.chars().filter(|c| !c.is_whitespace());
        let first = marks.next();
        self.class == Class::Text
            && matches!(first, Some('-' | '*' | '_'))
            && marks.clone().count() >= 2
            && marks.all(|c| Some(c) == first)
    }

    /// The text of a list item.
    fn bullet(&self) -> Option<&'a str> {
        let rest = self.text.trim_start().strip_prefix(['-', '*', '+'])?;
        (self.class == Class::Text && rest.starts_with([' ', '\t'])).then(|| rest.trim())
    }
}

/// One list item, before anything is known about its content.
#[derive(Debug, Default)]
struct Item {
    parts: Vec<Part>,
}

#[derive(Debug)]
enum Part {
    Text(String),
    Code(Vec<String>),
}

fn items(lines: &[Line<'_>], source: Source, problems: &mut Vec<String>) -> Vec<Item> {
    let mut items: Vec<Item> = Vec::new();
    let mut list_indent = 0;
    let mut code_indent = 0;
    let mut blank = false;
    for (i, line) in lines.iter().enumerate() {
        let after_blank = std::mem::take(&mut blank);
        // GitHub drops the indentation in the commit, so these would end the
        // section there, and the entries below would be missing.
        if source != Source::Commit
            && !items.is_empty()
            && line.indent() >= 2
            && (line.class == Class::Comment || line.has_heading_marks() || line.is_rule())
        {
            problems.push(format!(
                "Headings, horizontal lines and comments inside an entry aren't possible: `{}`.",
                shorten(line.text.trim())
            ));
            continue;
        }
        match line.class {
            // A template can explain the section in a comment. After the entries,
            // it's the beginning of what a bot has added.
            Class::Comment if items.is_empty() => continue,
            Class::Comment => break,
            Class::Fence | Class::Code => {
                let Some(item) = items.last_mut() else {
                    problems.push(
                        "The `## Changelog` section starts with a code block instead of an entry."
                            .into(),
                    );
                    break;
                };
                if line.class == Class::Fence && after_blank && line.indent() == 0 {
                    if source != Source::Commit {
                        lost_entries(&lines[i..], problems);
                    }
                    break;
                }
                if line.class == Class::Fence {
                    code_indent = line.indent();
                    item.parts.push(Part::Code(Vec::new()));
                }
                if let Some(Part::Code(code)) = item.parts.last_mut() {
                    let spaces = line.text.bytes().take_while(|b| matches!(b, b' ' | b'\t'));
                    let cut = spaces.take(code_indent).count();
                    code.push(line.text[cut..].trim_end().to_string());
                }
                continue;
            }
            Class::Text => {}
        }
        if line.text.trim().is_empty() {
            blank = true;
            continue;
        }
        if line.is_heading() || line.is_rule() {
            break;
        }
        if let Some(text) = line.bullet() {
            if source != Source::Commit && !items.is_empty() && line.indent() > list_indent + 1 {
                problems.push(format!(
                    "Lists inside an entry aren't possible: `{}`. Make it a sentence or an entry of its own.",
                    text.replace('`', "")
                ));
                continue;
            }
            // In a commit, only the beginning of an entry starts a new one.
            if source != Source::Commit || items.is_empty() || starts_entry(text) {
                if items.is_empty() {
                    list_indent = line.indent();
                }
                items.push(Item {
                    parts: vec![Part::Text(text.into())],
                });
                continue;
            }
        }
        let text = line.text.trim();
        let Some(item) = items.last_mut() else {
            // `None` and `Part of #1` don't have to be a list.
            items.push(Item {
                parts: vec![Part::Text(text.into())],
            });
            continue;
        };
        if after_blank && field(text).is_none() {
            if line.indent() >= 2 && source != Source::Commit {
                problems.push(format!(
                    "An entry is one paragraph, but this one goes on after an empty line: `{}`. \
                     Remove the empty line.",
                    text.replace('`', "")
                ));
                continue;
            }
            if source != Source::Commit {
                lost_entries(&lines[i..], problems);
            }
            break;
        }
        item.parts.push(Part::Text(text.into()));
    }
    items
}

/// Text or a code block that belongs to no entry ends the section. Entries below it
/// would silently be missing.
fn lost_entries(rest: &[Line<'_>], problems: &mut Vec<String>) {
    let lost = rest
        .iter()
        .take_while(|l| !l.is_heading() && !l.is_rule() && l.class != Class::Comment)
        .filter_map(Line::bullet)
        .find(|text| starts_entry(text));
    if let Some(text) = lost {
        problems.push(format!(
            "This entry isn't read, because text or code above it ends the section: `{}`. \
             Keep all entries in one list, and indent a code block that belongs to one.",
            text.replace('`', "")
        ));
    }
}

static HEADER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^([A-Za-z]+)(?: \(([^)]*)\))?(?: #([0-9]+))?:(?:\s+(.*))?$").unwrap()
});
static PART_OF: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^part of #([0-9]+)\.?$").unwrap());
static PACKAGE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[@A-Za-z0-9_./-]+$").unwrap());
pub(super) static DATE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[0-9]{4}-(0[1-9]|1[0-2])-(0[1-9]|[12][0-9]|3[01])$").unwrap());

/// Lines that can announce a removal or have one, as git searches for them. They have to
/// find everything that the parser accepts, with any case and spacing.
pub(super) const REMOVAL_LINES: [&str; 2] = [
    "^[[:space:]]*Removal:",
    "^[[:space:]]*([-*+][[:space:]]+)?Removed.*#[0-9]",
];

fn is_none(text: &str) -> bool {
    text.trim_end_matches('.').eq_ignore_ascii_case("none")
}

fn starts_entry(text: &str) -> bool {
    is_none(text)
        || PART_OF.is_match(text)
        || HEADER
            .captures(text)
            .is_some_and(|c| c[1].parse::<Kind>().is_ok())
}

/// Split `Upgrade: text` into its field and the text.
fn field(line: &str) -> Option<(&'static str, &str)> {
    let (name, rest) = line.split_once(':')?;
    let name = ["Upgrade", "Removal", "Package"]
        .into_iter()
        .find(|f| f.eq_ignore_ascii_case(name))?;
    Some((name, rest.trim()))
}

/// The length at which GitHub wraps the text in a squash commit.
const WRAP: usize = 72;

/// The words of a line with their lengths.
fn words(text: &str) -> Vec<(&str, usize)> {
    text.split_whitespace()
        .map(|word| (word, word.chars().count()))
        .collect()
}

/// The line that GitHub writes if it starts one with the first of these words.
fn wrapped_line(words: &[(&str, usize)]) -> String {
    let mut width = 0;
    let fitting = words.iter().take_while(|(_, length)| {
        let first = width == 0;
        width += length + usize::from(!first);
        first || width <= WRAP
    });
    fitting.map(|(word, _)| *word).collect::<Vec<_>>().join(" ")
}

/// Add the lines that GitHub makes of these words.
fn wrap(mut words: &[(&str, usize)], out: &mut String) {
    while !words.is_empty() {
        let line = wrapped_line(words);
        words = &words[line.split(' ').count()..];
        out.push_str(&line);
        out.push('\n');
    }
}

/// The first line that would hide the section or start a second one, if GitHub breaks
/// this line of the text around it there. `until` has the lines up to the section, and
/// is `None` for a line below it.
fn hiding_line(text: &str, until: Option<&[Line<'_>]>) -> Option<String> {
    let words = words(text);
    (0..words.len()).find_map(|start| {
        let line = wrapped_line(&words[start..]);
        let first = *scan(&line).first()?;
        let hides = match (first.class, until) {
            (Class::Text | Class::Code, _) => first.is_changelog_heading(),
            (Class::Fence | Class::Comment, None) => false,
            (Class::Fence | Class::Comment, Some(until)) => {
                let mut commit = String::new();
                wrap(&words[start..], &mut commit);
                for line in until {
                    if line.class == Class::Text {
                        wrap(&self::words(line.text), &mut commit);
                    } else {
                        commit.push_str(line.text);
                        commit.push('\n');
                    }
                }
                commit.push_str("## Changelog");
                !scan(&commit).last()?.is_changelog_heading()
            }
        };
        hides.then_some(line)
    })
}

/// The first line that would change its meaning, if GitHub breaks this line of an entry
/// there. How long the text before it is doesn't matter, because people edit commits.
fn unsafe_line(text: &str, starts_entry_here: bool) -> Option<String> {
    let words = words(text);
    // The kind or the name of a field can only be alone if the next word is long. How
    // long depends on the indentation, so half a line is already too much.
    let first = if starts_entry_here || field(text).is_some() {
        let fits = matches!(words[..], [(_, a), (_, b), ..] if a + b <= WRAP / 2);
        1 + usize::from(fits)
    } else {
        0
    };
    (first..words.len())
        .map(|start| wrapped_line(&words[start..]))
        .find(|line| {
            field(line).is_some()
                || scan(line).first().is_some_and(|line| {
                    line.class != Class::Text
                        || line.has_heading_marks()
                        || line.is_rule()
                        || line.bullet().is_some_and(starts_entry)
                })
        })
}

enum Parsed {
    Entry(Entry),
    PartOf(u64),
    None,
}

impl Item {
    fn parse(self, source: Source) -> Result<Parsed, Vec<String>> {
        // The entry's own text, and then the fields in the order they appear.
        let mut fields: Vec<(&str, String, Option<String>)> = vec![("", String::new(), None)];
        let mut problems = Vec::new();
        let unsafe_line = self
            .parts
            .iter()
            .enumerate()
            .find_map(|(i, part)| match part {
                Part::Text(line) => unsafe_line(line, i == 0),
                Part::Code(_) => None,
            });
        for part in self.parts {
            match part {
                Part::Text(line) => {
                    let line = match field(&line) {
                        Some((name, rest)) => {
                            if fields.iter().any(|(n, ..)| *n == name) {
                                problems
                                    .push(format!("An entry has more than one `{name}:` line."));
                            }
                            fields.push((name, String::new(), None));
                            rest
                        }
                        None => line.as_str(),
                    };
                    let (name, text, code) = fields.last_mut().expect("starts with the text");
                    if code.is_some() && !line.is_empty() {
                        problems.push(format!(
                            "The text after the code block of `{name}:` would be lost. Put it above the code block."
                        ));
                    }
                    if !text.is_empty() && !line.is_empty() {
                        text.push(' ');
                    }
                    text.push_str(line);
                }
                Part::Code(lines) => {
                    let (name, _, code) = fields.last_mut().expect("starts with the text");
                    if *name != "Upgrade" {
                        problems.push(
                            "Only the `Upgrade:` line of an entry can have a code block.".into(),
                        );
                    } else if code.replace(lines.join("\n")).is_some() {
                        problems.push("An `Upgrade:` line can have only one code block.".into());
                    }
                }
            }
        }
        let head = fields[0].1.clone();
        if fields.len() == 1 && problems.is_empty() {
            if is_none(&head) {
                return Ok(Parsed::None);
            }
            if let Some(number) = PART_OF.captures(&head).and_then(|c| c[1].parse().ok()) {
                return Ok(Parsed::PartOf(number));
            }
        }
        let quoted = shorten(&head);
        let Some(header) = HEADER.captures(&head) else {
            problems.push(format!(
                "This isn't an entry: `{quoted}`. An entry is a list item that starts with its kind, \
                 such as `- Fixed: `. The kinds are {}. Without an entry, write `None` or `Part of #123`.",
                kinds()
            ));
            return Err(problems);
        };
        let Ok(kind) = header[1].parse::<Kind>() else {
            problems.push(format!(
                "`{}` isn't a kind of entry. The kinds are {}.",
                &header[1],
                kinds()
            ));
            return Err(problems);
        };
        let experimental = match header.get(2).map(|q| q.as_str()) {
            None => false,
            Some(q) if q.eq_ignore_ascii_case("experimental") => true,
            Some(q) => {
                problems.push(format!(
                    "`{kind} ({})` isn't possible. Only `(experimental)` can follow the kind.",
                    q.replace('`', "")
                ));
                false
            }
        };
        let mut entry = Entry {
            kind,
            experimental,
            text: header.get(4).map_or("", |t| t.as_str()).to_string(),
            upgrade: None,
            announced_in: header.get(3).and_then(|n| n.as_str().parse().ok()),
            removal: None,
            package: None,
        };
        if let Some(number) = header.get(3)
            && entry.announced_in.is_none()
        {
            problems.push(format!(
                "`#{}` in `{quoted}` isn't the number of a pull request.",
                number.as_str()
            ));
            return Err(problems);
        }
        if entry.text.is_empty() {
            problems.push(format!("A `{kind}` entry has no text."));
        }
        if source == Source::Description
            && let Some(line) = unsafe_line
        {
            problems.push(match line.split_once(':') {
                Some((name, _)) if field(&line).is_some() => format!(
                    "Start a new line for `{name}:` in `{quoted}`, or use another word if it's only text."
                ),
                _ => format!(
                    "GitHub wraps the text in the commit, and a line that starts with `{}` would end \
                     the entry `{quoted}`. Use other words, or put it in backticks.",
                    shorten(&line).replace('`', "")
                ),
            });
        }
        for (name, text, code) in fields.into_iter().skip(1) {
            if text.is_empty() && code.is_none() {
                problems.push(format!("`{name}:` has no text in `{quoted}`."));
                continue;
            }
            match name {
                "Upgrade" => {
                    entry.upgrade = Some(match code {
                        Some(code) if text.is_empty() => code,
                        Some(code) => format!("{text}\n\n{code}"),
                        None => text,
                    });
                }
                "Removal" => {
                    if !crate::release::is_version(&text) && !DATE.is_match(&text) {
                        problems.push(format!(
                            "`Removal: {}` has to be a version such as `3.0.0` or a date such as `2027-06-01`.",
                            text.replace('`', "")
                        ));
                    }
                    entry.removal = Some(text);
                }
                _ => {
                    if !PACKAGE.is_match(&text) {
                        problems.push(format!(
                            "`Package: {}` has to be the name of one package.",
                            text.replace('`', "")
                        ));
                    }
                    entry.package = Some(text);
                }
            }
        }
        entry.check(&quoted, &mut problems);
        if problems.is_empty() {
            Ok(Parsed::Entry(entry))
        } else {
            Err(problems)
        }
    }
}

impl Entry {
    fn check(&self, quoted: &str, problems: &mut Vec<String>) {
        if matches!(self.kind, Kind::Breaking | Kind::Deprecated) && self.upgrade.is_none() {
            problems.push(format!(
                "`{quoted}` needs an `Upgrade:` line that says what users have to do."
            ));
        }
        if self.removal.is_some() && self.kind != Kind::Deprecated {
            problems.push(format!(
                "`Removal:` in `{quoted}` is only for `Deprecated` entries."
            ));
        }
        if self.kind == Kind::Removed {
            if self.experimental {
                problems.push(format!(
                    "`{quoted}`: use `Breaking (experimental)` when a part of an experimental feature is gone."
                ));
            } else if self.announced_in.is_none() {
                problems.push(format!(
                    "`{quoted}` has to name the pull request that announced the removal, such as \
                     `Removed #123: `. If nothing announced it, it's `Breaking`."
                ));
            }
        } else if self.announced_in.is_some() {
            problems.push(format!(
                "Only `Removed` has a number before the colon, not `{quoted}`."
            ));
        }
    }
}

fn kinds() -> String {
    Kind::iter()
        .map(|k| format!("`{k}`"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The beginning of a text, fit for being quoted as code.
fn shorten(text: &str) -> String {
    let text = text.replace('`', "");
    let mut short: String = text.chars().take(60).collect();
    if short.len() < text.len() {
        short.push('…');
    }
    short
}

#[cfg(test)]
#[path = "entry_tests.rs"]
pub mod tests;
