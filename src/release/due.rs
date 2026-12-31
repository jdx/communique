//! Whether a scheduled run should start a release: `release start --if-due`

use std::time::{SystemTime, UNIX_EPOCH};

use super::finish::merge_title;
use super::{Context, ReleaseConfig};
use crate::error::{Error, Result};

const HOUR: u64 = 60 * 60;
/// Subtracted from `release.every`. A release that came out just after the time
/// of the daily run would otherwise wait for one more day.
const SLACK: u64 = 12 * HOUR;

/// Seconds in a setting such as `7d`, `12h` or `2w`.
pub(super) fn parse_every(value: &str) -> Result<u64> {
    let unit = match value.chars().last() {
        Some('h') => Some(HOUR),
        Some('d') => Some(24 * HOUR),
        Some('w') => Some(7 * 24 * HOUR),
        _ => None,
    };
    unit.and_then(|unit| {
        let digits = &value[..value.len() - 1];
        // `parse` alone would also take "+7".
        let number: u64 = digits
            .bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| digits.parse().ok())??;
        number.checked_mul(unit).filter(|seconds| *seconds > 0)
    })
    .ok_or_else(|| {
        Error::Config(format!(
            "release.every must be a number of hours, days or weeks, such as \"12h\", \"7d\" or \
             \"2w\", got '{value}'"
        ))
    })
}

/// The type of a conventional commit: `feat` in `feat(cli)!: add a flag`.
fn commit_type(subject: &str) -> Option<&str> {
    let (head, _) = subject.split_once(": ")?;
    let head = head.strip_suffix('!').unwrap_or(head);
    let name = match head.split_once('(') {
        Some((name, scope)) => {
            scope.strip_suffix(')')?;
            name
        }
        None => head,
    };
    (!name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
        .then_some(name)
}

impl ReleaseConfig {
    fn is_releasable(&self, subject: &str) -> bool {
        self.types.as_ref().is_none_or(|types| {
            commit_type(subject)
                .is_some_and(|kind| types.iter().any(|t| t.eq_ignore_ascii_case(kind)))
        })
    }
}

/// Why no release is due yet, or `None` if one is.
pub(super) fn not_due_yet(ctx: &Context, last: Option<&str>) -> Result<Option<String>> {
    let config = &ctx.config;
    if config.condition.is_some() {
        return Err(Error::Config(
            "--if-due can't decide by release.if yet. Set `every` or `types` instead".into(),
        ));
    }
    if config.every.is_none() && config.types.is_none() {
        return Err(Error::Config(
            "nothing says when a release is due. Set `every` or `types` under [release] in \
             communique.toml"
                .into(),
        ));
    }
    let (Some(every), Some(last)) = (&config.every, last) else {
        return Ok(None);
    };
    let every_seconds = parse_every(every)?;
    let wait = every_seconds - SLACK.min(every_seconds / 2);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let age = now.saturating_sub(ctx.repo.commit_time(last)?);
    Ok((age < wait).then(|| {
        format!(
            "No release is due: the last one is {} old, and `every` is {every}",
            readable(age)
        )
    }))
}

/// Why the commits up to `source` need no release, or `None` if they do.
pub(super) fn nothing_worth_releasing(
    ctx: &Context,
    last: Option<&str>,
    source: &str,
) -> Result<Option<String>> {
    let Some(types) = &ctx.config.types else {
        return Ok(None);
    };
    let subjects = ctx.repo.subjects(last, source)?;
    // The merge that `release finish` made is part of the last release.
    let merges_release = |subject: &str| {
        subject.split(' ').nth(2).is_some_and(|tag| {
            ctx.config.version_of_tag(tag).is_some()
                && subject
                    .strip_prefix(&merge_title(tag, &ctx.base))
                    .is_some_and(|rest| rest.starts_with(" (#"))
        })
    };
    if subjects
        .iter()
        .any(|s| ctx.config.is_releasable(s) && !merges_release(s))
    {
        return Ok(None);
    }
    Ok(Some(format!(
        "No release is due: there is no tested commit of the types {} since the last one",
        types.join(", ")
    )))
}

fn readable(seconds: u64) -> String {
    let hours = seconds / HOUR;
    match hours / 24 {
        0 => format!("{hours}h"),
        days => format!("{days}d {}h", hours % 24),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_takes_hours_days_and_weeks() {
        assert_eq!(parse_every("12h").unwrap(), 12 * HOUR);
        assert_eq!(parse_every("7d").unwrap(), 168 * HOUR);
        assert_eq!(parse_every("2w").unwrap(), 336 * HOUR);
        for bad in [
            "",
            "d",
            "7",
            "0d",
            "-1d",
            "+7d",
            "1.5d",
            "7 d",
            "7é",
            "9999999999999999999d",
        ] {
            let error = parse_every(bad).unwrap_err().to_string();
            assert!(error.contains("release.every"), "{bad}: {error}");
        }
    }

    #[test]
    fn commit_types() {
        assert_eq!(commit_type("feat: a"), Some("feat"));
        assert_eq!(commit_type("fix(cli)!: a: b"), Some("fix"));
        for other in ["Merge x", "feature", "a b: c", "fix(: a", ": a", "fix:a"] {
            assert_eq!(commit_type(other), None, "{other}");
        }
    }
}
