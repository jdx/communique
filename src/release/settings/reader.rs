//! Reads `communique.toml` while remembering where every value is, so that an
//! error can point at its line.

use std::cell::RefCell;
use std::ops::{Deref, Range};

use toml::Spanned;
use toml::de::{DeTable, DeValue};

use crate::error::{Error, Result};

pub type Span = Range<usize>;

/// A value and its place in the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct At<T> {
    pub value: T,
    pub span: Span,
}

impl<T> At<T> {
    pub fn new(value: T, span: Span) -> Self {
        Self { value, span }
    }
}

impl<T> Deref for At<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.value
    }
}

/// The text of the file, for errors.
#[derive(Debug, Clone)]
pub struct Source {
    pub path: String,
    pub text: String,
}

impl Source {
    /// An error at a place in the file. `help` says what to do about it.
    pub fn error(&self, span: &Span, message: impl Into<String>, help: impl Into<String>) -> Error {
        Error::Setting {
            message: message.into(),
            help: help.into(),
            src: jdx_err::Source::new(self.path.clone(), self.text.clone()),
            span: span.clone().into(),
        }
    }

    pub fn parse(&self) -> Result<Spanned<DeTable<'_>>> {
        DeTable::parse(&self.text).map_err(|err| Error::Toml {
            message: err.message().to_string(),
            src: jdx_err::Source::new(self.path.clone(), self.text.clone()),
            span: err.span().unwrap_or(0..0).into(),
        })
    }
}

/// One table. It notes which settings the code asks for, so that `finish` can
/// name the known ones when it finds another.
pub struct Section<'a> {
    pub source: &'a Source,
    /// As written in the file, such as `build.tak`.
    pub name: String,
    /// Where its name is.
    pub span: Span,
    entries: Vec<(&'a str, Span, &'a Spanned<DeValue<'a>>)>,
    asked: RefCell<Vec<&'static str>>,
}

impl<'a> Section<'a> {
    pub fn new(source: &'a Source, name: String, span: Span, table: &'a DeTable<'a>) -> Self {
        let mut entries: Vec<_> = table
            .iter()
            .map(|(key, value)| (key.get_ref().as_ref(), key.span(), value))
            .collect();
        // The order of the file, not of the alphabet.
        entries.sort_by_key(|(_, span, _)| span.start);
        Self {
            source,
            name,
            span,
            entries,
            asked: RefCell::default(),
        }
    }

    pub fn error(&self, span: &Span, message: impl Into<String>, help: impl Into<String>) -> Error {
        self.source.error(span, message, help)
    }

    /// The setting's full name, for messages.
    fn full(&self, key: &str) -> String {
        if self.name.is_empty() {
            key.to_string()
        } else {
            format!("{}.{key}", self.name)
        }
    }

    pub fn get(&self, key: &'static str) -> Option<(&Span, &'a Spanned<DeValue<'a>>)> {
        self.asked.borrow_mut().push(key);
        self.entries
            .iter()
            .find(|(name, ..)| *name == key)
            .map(|(_, span, value)| (span, *value))
    }

    pub fn keys(&self) -> impl Iterator<Item = (&'a str, &Span)> {
        self.entries.iter().map(|(key, span, _)| (*key, span))
    }

    pub fn wrong_type(&self, key: &str, expected: &str, value: &Spanned<DeValue>) -> Error {
        self.error(
            &value.span(),
            format!(
                "`{}` must be {expected}, not {}",
                self.full(key),
                kind(value.get_ref())
            ),
            format!("Write {expected} here."),
        )
    }

    fn string(&self, key: &str, value: &Spanned<DeValue>, expected: &str) -> Result<At<String>> {
        match value.get_ref().as_str() {
            Some(text) if text.trim().is_empty() => Err(self.error(
                &value.span(),
                format!("`{}` is empty", self.full(key)),
                "Write a value, or remove the setting.",
            )),
            Some(text) => Ok(At::new(text.to_string(), value.span())),
            None => Err(self.wrong_type(key, expected, value)),
        }
    }

    pub fn str(&self, key: &'static str) -> Result<Option<At<String>>> {
        self.get(key)
            .map(|(_, value)| self.string(key, value, "a string"))
            .transpose()
    }

    /// One of a few words.
    pub fn choice<T: Copy>(
        &self,
        key: &'static str,
        choices: &[(&str, T)],
    ) -> Result<Option<At<T>>> {
        let Some(text) = self.str(key)? else {
            return Ok(None);
        };
        match choices.iter().find(|(name, _)| *name == text.value) {
            Some((_, value)) => Ok(Some(At::new(*value, text.span))),
            None => {
                let names: Vec<_> = choices.iter().map(|(name, _)| *name).collect();
                Err(self.unknown_word(&text, &format!("`{}`", self.full(key)), &names))
            }
        }
    }

    pub fn unknown_word(&self, text: &At<String>, what: &str, known: &[&str]) -> Error {
        self.error(
            &text.span,
            format!("{what} can't be \"{}\"", text.value),
            format!(
                "{}Known are {}.",
                did_you_mean(text, known),
                quoted_list(known, '"')
            ),
        )
    }

    pub fn strs(&self, key: &'static str) -> Result<Option<Vec<At<String>>>> {
        const EXPECTED: &str = "a list of strings";
        let Some((_, value)) = self.get(key) else {
            return Ok(None);
        };
        let Some(array) = value.get_ref().as_array() else {
            return Err(self.wrong_type(key, EXPECTED, value));
        };
        let mut list: Vec<At<String>> = Vec::new();
        for item in array.iter() {
            let item = self.string(key, item, EXPECTED)?;
            if list.iter().any(|other| other.value == item.value) {
                return Err(self.error(
                    &item.span,
                    format!("`{}` lists \"{}\" twice", self.full(key), item.value),
                    "Remove one of them.",
                ));
            }
            list.push(item);
        }
        Ok(Some(list))
    }

    /// Like `strs`, but an empty list makes no sense.
    pub fn some_strs(&self, key: &'static str) -> Result<Option<Vec<At<String>>>> {
        let list = self.strs(key)?;
        if let Some(list) = &list
            && list.is_empty()
            && let Some((_, value)) = self.get(key)
        {
            return Err(self.error(
                &value.span(),
                format!("`{}` is an empty list", self.full(key)),
                "List at least one, or remove the setting.",
            ));
        }
        Ok(list)
    }

    pub fn bool(&self, key: &'static str) -> Result<Option<At<bool>>> {
        self.get(key)
            .map(|(_, value)| match value.get_ref().as_bool() {
                Some(flag) => Ok(At::new(flag, value.span())),
                None => Err(self.wrong_type(key, "`true` or `false`", value)),
            })
            .transpose()
    }

    pub fn table(&self, key: &'static str) -> Result<Option<Section<'a>>> {
        self.get(key)
            .map(|(span, value)| self.child(key, span, value))
            .transpose()
    }

    fn child(
        &self,
        key: &str,
        span: &Span,
        value: &'a Spanned<DeValue<'a>>,
    ) -> Result<Section<'a>> {
        match value.get_ref() {
            DeValue::Table(table) => Ok(Section::new(
                self.source,
                self.full(key),
                span.clone(),
                table,
            )),
            _ => Err(self.wrong_type(key, "a table", value)),
        }
    }

    /// All entries as tables, for sections such as `[build.*]`.
    pub fn children(&self) -> Result<Vec<(At<String>, Section<'a>)>> {
        self.entries
            .iter()
            .map(|(key, span, value)| {
                let name = At::new(key.to_string(), span.clone());
                let plain = key.starts_with(|c: char| c.is_ascii_alphanumeric())
                    && key
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
                if !plain {
                    return Err(self.error(
                        span,
                        format!("\"{key}\" can't be the name of a section"),
                        "Use letters, digits, `-`, `_` and `.`, and start with a letter or digit.",
                    ));
                }
                Ok((name, self.child(key, span, value)?))
            })
            .collect()
    }

    /// All entries as strings, for tables whose keys the user chooses.
    pub fn string_map(&self) -> Result<Vec<(At<String>, At<String>)>> {
        self.entries
            .iter()
            .map(|(key, span, value)| {
                Ok((
                    At::new(key.to_string(), span.clone()),
                    self.string(key, value, "a string")?,
                ))
            })
            .collect()
    }

    /// All entries, for tables whose keys the user chooses.
    pub fn entries(&self) -> impl Iterator<Item = (At<String>, &'a Spanned<DeValue<'a>>)> {
        self.entries
            .iter()
            .map(|(key, span, value)| (At::new(key.to_string(), span.clone()), *value))
    }

    /// The table that a list item or map value is.
    pub fn nested(&self, value: &'a Spanned<DeValue<'a>>) -> Option<Section<'a>> {
        value
            .get_ref()
            .as_table()
            .map(|table| Section::new(self.source, self.name.clone(), value.span(), table))
    }

    pub fn required<T>(&self, value: Option<T>, key: &str, example: &str) -> Result<T> {
        value.ok_or_else(|| {
            self.error(
                &self.span,
                format!("[{}] needs `{key}`", self.name),
                format!("Add `{key} = {example}`."),
            )
        })
    }

    /// Complain about settings that nothing asked for. `elsewhere` explains the
    /// ones that exist but don't belong here.
    pub fn finish(&self, elsewhere: &[(&str, &str)]) -> Result<()> {
        let asked = self.asked.borrow();
        for (key, span, _) in &self.entries {
            if asked.contains(key) {
                continue;
            }
            if let Some((_, why)) = elsewhere.iter().find(|(name, _)| name == key) {
                return Err(self.error(
                    span,
                    format!("`{}` doesn't fit here", self.full(key)),
                    why.to_string(),
                ));
            }
            let mut known = asked.clone();
            known.sort_unstable();
            known.dedup();
            let place = if self.name.is_empty() {
                "communique.toml".to_string()
            } else {
                format!("[{}]", self.name)
            };
            return Err(self.error(
                span,
                format!("`{key}` isn't a setting of {place}"),
                format!(
                    "{}Known are {}. This is communique {}; a newer one may know more.",
                    did_you_mean(key, &known),
                    quoted_list(&known, '`'),
                    env!("CARGO_PKG_VERSION")
                ),
            ));
        }
        Ok(())
    }
}

fn kind(value: &DeValue) -> &'static str {
    match value {
        DeValue::String(_) => "a string",
        DeValue::Integer(_) | DeValue::Float(_) => "a number",
        DeValue::Boolean(_) => "`true` or `false`",
        DeValue::Datetime(_) => "a date",
        DeValue::Array(_) => "a list",
        DeValue::Table(_) => "a table",
    }
}

pub fn quoted_list(names: &[&str], quote: char) -> String {
    let names: Vec<_> = names
        .iter()
        .map(|name| format!("{quote}{name}{quote}"))
        .collect();
    match names.split_last() {
        None => "none".into(),
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
    }
}

/// `Did you mean X? `, or nothing when no name is close.
pub fn did_you_mean(word: &str, known: &[&str]) -> String {
    known
        .iter()
        .map(|name| (distance(word, name), name))
        .filter(|(distance, name)| *distance <= name.len().max(word.len()).div_ceil(3))
        .min_by_key(|(distance, _)| *distance)
        .map(|(_, name)| format!("Did you mean `{name}`? "))
        .unwrap_or_default()
}

/// Levenshtein distance.
fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = (diagonal + usize::from(x != *y))
                .min(above + 1)
                .min(row[j] + 1);
            diagonal = above;
        }
    }
    row[b.len()]
}
