//! Templates, written in Tera, and conditions, written in expr. Both see only
//! the values they are given: no environment, no files and no clock.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;

use super::reader::{did_you_mean, quoted_list};

/// Values of the version, which every template knows.
pub const VERSION: &[&str] = &[
    "version",
    "major",
    "minor",
    "patch",
    "prerelease",
    "tag",
    "commit",
];

/// What a template or condition may use.
#[derive(Debug, Clone, Default)]
pub struct Values(BTreeMap<&'static str, String>);

impl Values {
    pub fn set(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.0.insert(name, value.into());
        self
    }

    pub fn version(version: &str, tag: &str, commit: &str) -> Self {
        let (numbers, _build) = version.split_once('+').unwrap_or((version, ""));
        let (numbers, prerelease) = numbers.split_once('-').unwrap_or((numbers, ""));
        let mut numbers = numbers.splitn(3, '.');
        let mut next = || numbers.next().unwrap_or_default().to_string();
        Self::default()
            .set("version", version)
            .set("major", next())
            .set("minor", next())
            .set("patch", next())
            .set("prerelease", prerelease)
            .set("tag", tag)
            .set("commit", commit)
    }

    pub fn get(&self, name: &str) -> &str {
        self.0.get(name).map(String::as_str).unwrap_or_default()
    }
}

fn known_only<'a>(
    used: impl IntoIterator<Item = &'a str>,
    known: &[&str],
) -> Result<(), (String, String)> {
    let mut used: Vec<_> = used.into_iter().filter(|v| !known.contains(v)).collect();
    used.sort_unstable();
    match used.first() {
        None => Ok(()),
        Some(name) => Err((
            format!("`{name}` isn't known here"),
            format!(
                "{}Known are {}.",
                did_you_mean(name, known),
                quoted_list(known, '`')
            ),
        )),
    }
}

/// Look at every variable in a template, also at the ones inside of conditions
/// that don't apply. The error holds a message and what to do.
pub fn check_template(template: &str, known: &[&str]) -> Result<(), (String, String)> {
    let mut tera = tera::Tera::new();
    tera.add_raw_template("setting", template)
        .map_err(|err| template_error(&err))?;
    let used = tera
        .get_template_variables("setting")
        .map_err(|err| template_error(&err))?;
    known_only(used, known)?;
    // The other spelling, from before `format`, outside of what Tera reads.
    static TERA: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?xs) \{%-?\s*raw\s*-?%\} .*? \{%-?\s*endraw\s*-?%\}
                | \{\{.*?\}\} | \{%.*?%\} | \{\#.*?\#\}",
        )
        .unwrap()
    });
    if TERA.replace_all(template, " ").contains("{version}") {
        return Err((
            "`{version}` is the old spelling".into(),
            "With `format`, write `{{ version }}`.".into(),
        ));
    }
    Ok(())
}

/// Whether a template that `check_template` accepts uses one of the values.
pub fn uses_any(template: &str, names: &[&str]) -> bool {
    let mut tera = tera::Tera::new();
    tera.add_raw_template("setting", template).is_ok()
        && tera
            .get_template_variables("setting")
            .is_ok_and(|used| used.into_iter().any(|name| names.contains(&name)))
}

/// A path without `.`, `folder/..` and doubled `/`, so that equal paths look equal.
pub fn plain_path(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." if parts.last().is_some_and(|last| *last != "..") => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    parts.join("/")
}

fn template_error(err: &tera::Error) -> (String, String) {
    (
        format!("the template can't be read: {}", err.to_string().trim()),
        "Templates are written in Tera: https://keats.github.io/tera/. \
         Text that really needs `{{` goes into `{% raw %}`."
            .into(),
    )
}

pub fn render(template: &str, values: &Values) -> Result<String, (String, String)> {
    let mut context = tera::Context::new();
    for (name, value) in &values.0 {
        context.insert(*name, value);
    }
    tera::Tera::one_off(template, &context, false).map_err(|err| template_error(&err))
}

/// Names that a condition uses, without strings, members, functions, map keys
/// and names it defines itself.
fn condition_names(code: &str) -> (Vec<String>, Vec<String>) {
    static TOKEN: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r#"(?xs)
            (?P<skip> //[^\n]* | /\*.*?\*/ | "(?:\\.|[^"\\])*" | '(?:\\.|[^'\\])*' | `[^`]*`
                | \#\w* | \d[\w]*(?:\.\d\w*)? )
            | (?P<name> [$A-Za-z_]\w* )
            | (?P<sign> \.\. | \S )"#,
        )
        .unwrap()
    });
    const WORDS: &[&str] = &[
        "and",
        "or",
        "not",
        "in",
        "contains",
        "startsWith",
        "endsWith",
        "matches",
        "let",
        "true",
        "false",
        "nil",
        "if",
        "else",
    ];
    let tokens: Vec<(bool, &str)> = TOKEN
        .captures_iter(code)
        .map(|found| (found.name("name").is_some(), found.get(0).unwrap().as_str()))
        .filter(|(_, text)| !text.starts_with("//") && !text.starts_with("/*"))
        .collect();
    let at = |i: Option<usize>| i.and_then(|i| tokens.get(i)).map_or("", |(_, text)| *text);
    let (mut names, mut functions, mut defined) = (Vec::new(), Vec::new(), Vec::new());
    for (i, (is_name, text)) in tokens.iter().enumerate() {
        if !is_name || WORDS.contains(text) {
            continue;
        }
        let (before, after) = (at(i.checked_sub(1)), at(Some(i + 1)));
        if before == "let" {
            defined.push(text.to_string());
        } else if after == "(" {
            functions.push(text.to_string());
        } else if before != "." && !(after == ":" && matches!(before, "{" | ",")) {
            names.push(text.to_string());
        }
    }
    names.retain(|name| !defined.contains(name));
    (names, functions)
}

/// Check a condition. expr itself only notices a wrong name when it gets that
/// far, so not in `true or typo`.
pub fn check_condition(code: &str, known: &[&str]) -> Result<(), (String, String)> {
    expr::compile(code).map_err(|err| {
        (
            format!("the condition can't be read: {err}"),
            "Conditions are written in expr: https://expr-lang.org/docs/language-definition".into(),
        )
    })?;
    let (names, functions) = condition_names(code);
    known_only(names.iter().map(String::as_str), known)?;
    let env = expr::Environment::new();
    for function in &functions {
        // Called without arguments, a function that exists complains about those.
        if let Err(err) = env.eval(&format!("{function}()"), &expr::Context::default())
            && err.to_string().to_lowercase().contains("unknown function")
        {
            return Err((
                format!("the condition uses an unknown function: `{function}`"),
                "See https://expr-lang.org/docs/language-definition for the known ones.".into(),
            ));
        }
        if ["now", "date", "duration", "timezone"].contains(&function.as_str()) {
            return Err((
                format!("the condition uses `{function}`, and conditions can't read the clock"),
                "Use only the values of the release, so that the same configuration always \
                 gives the same plan."
                    .into(),
            ));
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
#[serde(untagged)]
pub enum Fact {
    Text(String),
    Number(f64),
    Whole(i64),
    Flag(bool),
    List(Vec<String>),
}

impl From<Fact> for expr::Value {
    fn from(fact: Fact) -> Self {
        match fact {
            Fact::Text(text) => text.into(),
            Fact::Number(number) => expr::Value::Float(number),
            Fact::Whole(number) => expr::Value::Integer(number),
            Fact::Flag(flag) => expr::Value::Bool(flag),
            Fact::List(list) => {
                expr::Value::Array(list.into_iter().map(expr::Value::from).collect())
            }
        }
    }
}

/// The version's values as a condition sees them, with numbers as numbers.
pub fn version_facts(values: &Values) -> Vec<(&'static str, Fact)> {
    VERSION
        .iter()
        .map(|name| {
            let text = values.get(name);
            let fact = match (*name, text.parse()) {
                ("major" | "minor" | "patch", Ok(number)) => Fact::Whole(number),
                _ => Fact::Text(text.to_string()),
            };
            (*name, fact)
        })
        .collect()
}

pub fn evaluate(code: &str, facts: Vec<(&'static str, Fact)>) -> Result<bool, (String, String)> {
    let mut context = expr::Context::default();
    for (name, fact) in facts {
        context.insert(name, fact);
    }
    let help = "A condition has to give `true` or `false`, such as `prerelease == ''`.";
    match expr::eval(code, &context) {
        Ok(value) => value.as_bool().ok_or_else(|| {
            (
                format!("the condition gives {value} instead of `true` or `false`"),
                help.into(),
            )
        }),
        Err(err) => Err((format!("the condition fails: {err}"), help.into())),
    }
}
