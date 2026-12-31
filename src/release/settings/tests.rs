use super::text::Values;
use super::*;
use crate::error::Error;

fn source(text: &str) -> Source {
    Source {
        path: "communique.toml".into(),
        text: text.into(),
    }
}

/// Reads and checks a file, as every command does.
fn load(text: &str) -> Result<Settings> {
    let settings = read(source(text))?.expect("the text has `format`");
    crate::release::plan::check(&settings)?;
    Ok(settings)
}

const HEAD: &str = "[release]\nformat = 0\n";

/// A small release that is fine, for tests that add one mistake.
const TOOL: &str = r#"
[build.tool]
type = "rust"
targets = ["x86_64-unknown-linux-gnu", "x86_64-pc-windows-msvc"]

[publish.github]
"#;

/// The setting under an error's label, the message and the advice.
fn error(text: &str) -> (String, String, String) {
    match load(text) {
        Err(Error::Setting {
            message,
            help,
            span,
            ..
        }) => {
            let marked = text[span.offset..span.offset + span.len].to_string();
            (marked, message, help)
        }
        Err(other) => panic!("no place in the file: {other}"),
        Ok(_) => panic!("no error for:\n{text}"),
    }
}

#[track_caller]
fn assert_error(text: &str, marked: &str, message: &str, help: &str) {
    let found = error(text);
    assert_eq!(found.0, marked, "{found:?}");
    assert!(found.1.contains(message), "{found:?}");
    assert!(found.2.contains(help), "{found:?}");
}

#[test]
fn a_file_without_format_has_no_release_settings() {
    assert!(read(source("")).unwrap().is_none());
    assert!(
        read(source("[release]\nchecks = [\"test\"]\n[build.tool]\n"))
            .unwrap()
            .is_none()
    );
}

#[test]
fn a_file_without_format_only_gets_warnings() {
    let ignored = ignored(&source(
        "contxt = \"\"\n[defaults]\nmodle = \"m\"\n[build.tool]\ntype = 1\n",
    ));
    assert_eq!(ignored.len(), 3, "{ignored:?}");
    assert!(
        ignored[0].contains("Did you mean `context`?"),
        "{ignored:?}"
    );
    assert!(ignored[1].contains("[build] is ignored without `format`"));
    assert!(ignored[2].contains("Did you mean `model`?"), "{ignored:?}");
}

#[test]
fn a_name_fills_in_what_it_can() {
    let settings = load(&format!("{HEAD}{TOOL}")).unwrap();
    let build = &settings.builds[0];
    assert_eq!(build.package.value, "tool");
    let options = build.for_target(&build.targets[0]);
    assert_eq!(build.bins(&options)[0].value, "tool");
    assert!(settings.archives.is_empty());
}

#[test]
fn both_ways_to_write_differences_mean_the_same() {
    let inline = r#"
[build.tool]
type = "rust"
targets = ["x86_64-unknown-linux-musl"]
on = {
  linux-musl = { tool = "cross" },
}
"#;
    let sections = r#"
[build.tool]
type = "rust"
targets = ["x86_64-unknown-linux-musl"]
[build.tool.on.linux-musl]
tool = "cross"
"#;
    for text in [inline, sections] {
        let settings = load(&format!("{HEAD}{text}")).unwrap();
        let build = &settings.builds[0];
        let tool = build.for_target(&build.targets[0]).tool.unwrap();
        assert_eq!(tool.value, Tool::Cross);
    }
}

#[test]
fn the_more_exact_difference_wins_wherever_it_is_written() {
    let settings = load(&format!(
        "{HEAD}{}",
        r#"
[build.tool]
type = "rust"
targets = ["x86_64-unknown-linux-musl", "aarch64-unknown-linux-musl"]
features = ["one"]
env = { A = "general", B = "general" }
[build.tool.on.aarch64-unknown-linux-musl]
runner = "exact"
[build.tool.on.linux-musl]
runner = "libc"
features = ["two"]
env = { B = "libc" }
[build.tool.on.linux]
runner = "family"
profile = "small"
"#
    ))
    .unwrap();
    let build = &settings.builds[0];
    let options: Vec<_> = build.targets.iter().map(|t| build.for_target(t)).collect();
    let runner = |i: usize| options[i].runner.as_ref().unwrap().to_string();
    assert_eq!([runner(0), runner(1)], ["libc", "exact"]);
    assert_eq!(options[1].profile.as_ref().unwrap().value, "small");
    // These two add up.
    let features: Vec<_> = options[1].features.iter().map(|f| f.as_str()).collect();
    assert_eq!(features, ["one", "two"]);
    let env: Vec<_> = options[1]
        .env
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect();
    assert_eq!(env, [("A", "general"), ("B", "libc")]);
}

#[test]
fn unknown_settings_are_errors_with_the_closest_name() {
    for (text, marked, help) in [
        ("[buid.tool]\n", "buid", "Did you mean `build`?"),
        ("[defaults]\nmodle = \"m\"\n", "modle", "`model`"),
        (
            "[build.tool]\ntype = \"rust\"\ntarget = []\n",
            "tool",
            "targets",
        ),
        (
            "[build.tool]\ntype = \"rust\"\ntargets = [\"x86_64-unknown-linux-gnu\"]\nprofil = \"a\"\n",
            "profil",
            "`profile`",
        ),
        (
            "[publish.github]\nfile = [\"archives\"]\n",
            "file",
            "`files`",
        ),
        (
            "[checksums]\nfile = \"a\"\nalgorythm = \"sha256\"\n",
            "algorythm",
            "`algorithm`",
        ),
    ] {
        let text = format!("{HEAD}{text}");
        let found = error(&text);
        assert_eq!(found.0, marked, "{found:?}");
        assert!(found.2.contains(help), "{found:?}");
    }
}

#[test]
fn release_settings_are_checked() {
    for (line, marked, message, help) in [
        (
            "format = 1",
            "1",
            "doesn't know format 1",
            "newer communique",
        ),
        ("format = \"0\"", "\"0\"", "a number", ""),
        (
            "format = 0\ntag = \"v{version}\"",
            "\"v{version}\"",
            "old spelling",
            "{{ version }}",
        ),
        (
            "format = 0\ntag = \"{% if major %}v{% endif %}{{ version }}\"",
            "\"{% if major %}v{% endif %}{{ version }}\"",
            "",
            "",
        ),
        (
            "format = 0\ntitle = \"chore: bump version\"",
            "\"chore: bump version\"",
            "doesn't name the version",
            "",
        ),
        (
            "format = 0\nevery = \"weekly\"",
            "\"weekly\"",
            "isn't a time",
            "\"7d\"",
        ),
        (
            "format = 0\nif = \"days > 6\"\nevery = \"7d\"",
            "\"days > 6\"",
            "replaces `every` and `types`",
            "",
        ),
        (
            "format = 0\nif = \"true or dayz > 6\"",
            "\"true or dayz > 6\"",
            "`dayz` isn't known",
            "`days`",
        ),
    ] {
        assert_error(&format!("[release]\n{line}\n"), marked, message, help);
    }
}

#[test]
fn a_release_can_have_a_condition() {
    let settings = load(
        "[release]\nformat = 0\n\
         if = \"days >= 6.5 and any(types, # in ['feat', 'fix']) or 'security' in types\"\n",
    )
    .unwrap();
    assert!(settings.release.condition.is_some());
}

#[test]
fn builds_are_checked() {
    for (build, marked, message, help) in [
        (
            "type = \"go\"\ntargets = [\"linux-amd64\"]",
            "\"go\"",
            "",
            "\"command\"",
        ),
        (
            "type = \"rust\"\ntargets = [\"linux-amd64\"]",
            "\"linux-amd64\"",
            "cargo doesn't know",
            "platforms",
        ),
        (
            "type = \"rust\"\ntargets = [\"amd64-linux\"]",
            "\"amd64-linux\"",
            "",
            "",
        ),
        (
            "type = \"rust\"\ntargets = [\"universal-apple-darwin\"]",
            "\"universal-apple-darwin\"",
            "several processors",
            "lipo",
        ),
        (
            "type = \"rust\"\ntargets = [\"x86_64-unknown-freebsd\"]",
            "\"x86_64-unknown-freebsd\"",
            "needs a runner",
            "runner",
        ),
        (
            "type = \"rust\"\ntargets = [\"x86_64-unknown-linux-gnu\", \"x86_64-unknown-linux-gnu\"]",
            "\"x86_64-unknown-linux-gnu\"",
            "twice",
            "",
        ),
        (
            "type = \"rust\"\ntargets = [\"x86_64-unknown-linux-gnu\"]\ncommand = \"make\"",
            "command",
            "",
            "only for `type = \"command\"`",
        ),
        (
            "type = \"command\"\ntargets = [\"linux-amd64\"]",
            "tool",
            "no `command`",
            "{{ out }}",
        ),
        (
            "type = \"command\"\ncommand = \"make\"\ntargets = [\"linux-amd64\"]\nfeatures = [\"a\"]",
            "features",
            "",
            "only for `type = \"rust\"`",
        ),
        (
            "type = \"command\"\ncommand = \"make {{ targt }}\"\ntargets = [\"linux-amd64\"]",
            "\"make {{ targt }}\"",
            "`targt` isn't known",
            "`target`",
        ),
        (
            "type = \"command\"\ncommand = \"make\"\ntargets = [\"linux-amd64\"]\nbins = [\"tool.exe\"]",
            "\"tool.exe\"",
            "without `.exe`",
            "\"tool\"",
        ),
        (
            "type = \"rust\"\ntargets = [\"x86_64-unknown-linux-gnu\"]\non = { linux-musl = { tool = \"cross\" } }",
            "linux-musl",
            "none of the targets",
            "",
        ),
        (
            "type = \"rust\"\ntargets = [\"x86_64-unknown-linux-gnu\"]\non = { linux = { package = \"a\" } }",
            "package",
            "",
            "same for all targets",
        ),
        (
            "type = \"rust\"\ntargets = [\"x86_64-unknown-linux-musl\"]\nglibc = \"2.28\"",
            "\"2.28\"",
            "no target that uses it",
            "",
        ),
        (
            "type = \"rust\"\ntargets = [\"x86_64-unknown-linux-gnu\"]\nenv = { COMMUNIQUE_X = \"1\" }",
            "COMMUNIQUE_X",
            "sets `COMMUNIQUE_X` itself",
            "",
        ),
    ] {
        let text = format!("{HEAD}[build.tool]\n{build}\n");
        assert_error(&text, marked, message, help);
    }
}

#[test]
fn other_sections_are_checked() {
    for (section, marked, message, help) in [
        (
            "[archive.tool]\nname = \"tool.tar.gz\"",
            "\"tool.tar.gz\"",
            "without the ending",
            "",
        ),
        (
            "[archive.tool]\nfiles = [\"docs/*.md\"]",
            "\"docs/*.md\"",
            "no wildcards",
            "",
        ),
        (
            "[archive.tool]\nfiles = [\"../secret\"]",
            "\"../secret\"",
            "isn't a path inside",
            "",
        ),
        (
            "[archive.tool]\nname = \"tool-{{ platform }}\"",
            "\"tool-{{ platform }}\"",
            "has no value",
            "platforms",
        ),
        (
            "[archive.tool]\nformat = \"binary\"\nfiles = [\"LICENSE\"]",
            "\"binary\"",
            "one bare program",
            "",
        ),
        (
            "[archive.tool]\nlinks = { t = \"tol\" }",
            "\"tol\"",
            "doesn't have",
            "`tool`",
        ),
        (
            "[archive.all]\nbuilds = [\"tol\"]",
            "\"tol\"",
            "no build tol",
            "`tool`",
        ),
        (
            "[generate.tool]\ntarget = \"x86_64-pc-windows-msvc\"\nfiles = { a = \"{{ bin }}\" }",
            "\"x86_64-pc-windows-msvc\"",
            "can't run there",
            "Linux",
        ),
        (
            "[generate.tool]\ntarget = \"aarch64-apple-darwin\"\nfiles = { a = \"{{ bin }}\" }",
            "\"aarch64-apple-darwin\"",
            "no target",
            "",
        ),
        (
            "[sign.apple]\nidentity = \"Me\"\nidentifier = \"me.{{ bin_name }}\"",
            "apple",
            "fits none",
            "",
        ),
        (
            "[sign.special]\narchives = [\"tool\"]",
            "special",
            "needs `type`",
            "\"external\"",
        ),
        (
            "[sign.special]\ntype = \"external\"",
            "special",
            "needs `on`",
            "windows",
        ),
        (
            "[notes]\nfile = \"N.md\"",
            "\"N.md\"",
            "isn't used",
            "source",
        ),
        (
            "[publish.packslip]\nresources = { man = \"tool.1\" }",
            "\"tool.1\"",
            "doesn't say where",
            "\"archive:\"",
        ),
        (
            "[publish.packslip]\nsigner = \"release.yml\"",
            "\"release.yml\"",
            "workflow file and the branch",
            "",
        ),
        (
            "[publish.other]\ntype = \"github\"",
            "other",
            "both have the type",
            "",
        ),
        (
            "[publish.crates-io]\npackages = [\"tool\"]\nif = \"true\"",
            "if",
            "",
            "can have a condition",
        ),
        (
            "[publish.crates-io]\npackages = [\"a\", \"a\"]",
            "\"a\"",
            "twice",
            "",
        ),
        (
            "[publish.crates-io]\npackages = [{ name = \"a\", tag = \"v{{ version }}\" }]",
            "\"v{{ version }}\"",
            "looks like one of the release",
            "{{ package }}",
        ),
        (
            "[publish.github-action]\nactions = [\"main.yml\"]",
            "\"main.yml\"",
            "isn't the file of an action",
            "",
        ),
        (
            "[publish.shop]\ntype = \"command\"\ncommand = \"x\"\nfiles = [\"tol\"]",
            "\"tol\"",
            "neither an archive nor a build",
            "`tool`",
        ),
        (
            "[publish.shop]\ntype = \"command\"\ncommand = \"x\"\nif = \"version\"",
            "\"version\"",
            "instead of `true` or `false`",
            "",
        ),
    ] {
        // `tool` twice at once would be an error of TOML itself.
        let text = format!("{HEAD}{TOOL}\n{section}\n");
        assert_error(&text, marked, message, help);
    }
}

#[test]
fn a_build_that_nothing_uses_is_an_error() {
    let text = format!(
        "{HEAD}{TOOL}\n[build.lib]\ntype = \"command\"\ncommand = \"make\"\n\
         targets = [\"linux-amd64\"]\nfiles = [\"lib.so\"]\n"
    );
    assert_error(&text, "lib", "nothing uses", "\"lib\"");
}

#[test]
fn templates_see_only_their_values() {
    let values = Values::version("1.2.3-beta.1", "v1.2.3-beta.1", "abc");
    let render = |text: &str| text::render(text, &values);
    assert_eq!(
        render("{{ major }}.{{ minor }}{% if prerelease %} --beta{% endif %} ${HOME}").unwrap(),
        "1.2 --beta ${HOME}"
    );
    assert_eq!(render("{% raw %}{{ x }}{% endraw %}").unwrap(), "{{ x }}");
    // Also in a branch that doesn't apply.
    let typo = text::check_template("{% if major %}{{ versoin }}{% endif %}", VERSION);
    assert!(typo.unwrap_err().1.contains("`version`"));
    for text in ["{{ get_env(name=\"HOME\") }}", "{{ now() }}", "{{ version"] {
        assert!(text::check_template(text, VERSION).is_err(), "{text}");
    }
}

#[test]
fn conditions_see_only_their_values() {
    let facts = |version: &str| text::version_facts(&Values::version(version, "", ""));
    let evaluate = |code: &str, version: &str| text::evaluate(code, facts(version)).unwrap();
    assert!(evaluate("prerelease == ''", "1.2.3"));
    assert!(!evaluate("prerelease == ''", "1.2.3-rc.1"));
    assert!(evaluate("major >= 1 and minor < 10", "1.2.3"));

    let check = |code: &str| text::check_condition(code, VERSION);
    for good in [
        "version startsWith '1.' // a comment with words",
        "let next = major + 1; next > 1",
        "any([1, 2], # > 1)",
        "{major: 1}.major == 1",
        "len(split(version, '.')) == 3",
    ] {
        assert!(check(good).is_ok(), "{good}: {:?}", check(good));
    }
    for bad in ["true or typo", "now() == 1", "env('HOME') == ''", "major >"] {
        assert!(check(bad).is_err(), "{bad}");
    }
}

#[test]
fn targets_have_three_kinds_of_names() {
    let parse = |name: &str| Target::parse(name).unwrap();
    let target = parse("x86_64-unknown-linux-musl");
    assert_eq!(
        (target.os.as_str(), target.arch.as_str()),
        ("linux", "x86_64")
    );
    assert_eq!(target.libc, Some(target::Libc::Musl));
    let target = parse("darwin-arm64");
    assert_eq!(
        (target.os.as_str(), target.arch.as_str()),
        ("darwin", "arm64")
    );
    assert_eq!(target.family, Family::Macos);
    assert_eq!(parse("any").family, Family::Any);
    assert_eq!(parse("arm-unknown-linux-musleabihf").family, Family::Linux);
    for wrong in ["", "linux", "amd64-linux", "x86_64--linux", "linux/amd64"] {
        assert!(Target::parse(wrong).is_err(), "{wrong}");
    }
}

#[test]
fn runners_of_github_are_known_and_others_are_not() {
    let runner = |name: &str| Runner::One(name.into());
    let target = |name: &str| Target::parse(name).unwrap();
    let linux = target("x86_64-unknown-linux-gnu");
    let arm = target("aarch64-unknown-linux-gnu");
    let windows_arm = target("aarch64-pc-windows-msvc");
    assert_eq!(runner("ubuntu-latest").can_run(&linux), Some(true));
    assert_eq!(runner("ubuntu-latest").can_run(&arm), Some(false));
    assert_eq!(runner("ubuntu-24.04-arm").can_run(&arm), Some(true));
    assert_eq!(runner("windows-latest").can_run(&windows_arm), Some(false));
    assert_eq!(
        runner("windows-latest").cargo_builds(&windows_arm),
        Some(true)
    );
    assert_eq!(runner("ubuntu-latest").cargo_builds(&arm), Some(false));
    assert_eq!(runner("ubuntu-large").can_run(&linux), None);
    assert_eq!(Runner::Labels(vec!["linux".into()]).can_run(&linux), None);
}

#[test]
fn compact_templates_and_old_placeholders_are_told_apart() {
    let check = |text| super::text::check_template(text, &["version"]);
    for text in [
        "v{{version}}",
        "{% raw %}{version}{% endraw %}{{ version }}",
    ] {
        assert!(check(text).is_ok(), "{text}");
    }
    for text in [
        "v{version}",
        "{{version}}-{version}",
        "{% raw %}a{% endraw %}{version}",
    ] {
        assert!(
            check(text).unwrap_err().0.contains("old spelling"),
            "{text}"
        );
    }
}

#[test]
fn short_rust_targets_are_not_reversed_names() {
    let target = super::target::Target::parse("wasm32-wasip1").unwrap();
    assert!(target.triple);
    assert_eq!(
        (target.os.as_str(), target.arch.as_str()),
        ("wasip1", "wasm32")
    );
    let error = super::target::Target::parse("amd64-linux").unwrap_err();
    assert!(error.contains("linux-amd64"), "{error}");
}
