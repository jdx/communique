use std::path::PathBuf;

use super::*;
use crate::release::compare::Comparison;

const HEAD: &str = "[release]\nformat = 0\n";

fn settings(text: &str) -> Result<Settings> {
    let source = Source {
        path: "communique.toml".into(),
        text: text.into(),
    };
    Ok(super::super::settings::read(source)?.expect("the text has `format`"))
}

fn plan_for(text: &str, project: &str, version: &str) -> Result<Plan> {
    let release = Release {
        project: project.into(),
        version: version.into(),
        tag: format!("v{version}"),
        commit: "0123456789".repeat(4),
    };
    Plan::new(&settings(text)?, &release, &None)
}

fn plan(text: &str) -> Plan {
    plan_for(&format!("{HEAD}{text}"), "tool", "1.2.3").unwrap()
}

fn message(text: &str) -> String {
    plan_for(&format!("{HEAD}{text}"), "tool", "1.2.3")
        .unwrap_err()
        .to_string()
}

fn names(plan: &Plan) -> Vec<&str> {
    plan.files.iter().map(|file| file.name.as_str()).collect()
}

fn steps(plan: &Plan) -> Vec<&str> {
    plan.steps.iter().map(|step| step.name.as_str()).collect()
}

/// Files of real releases that the format has no setting for.
const NOT_COVERED: &[(&str, &[&str])] = &[(
    "mise",
    &[
        "SHASUMS256.asc",
        "SHASUMS256.txt.minisig",
        "SHASUMS512.asc",
        "SHASUMS512.txt",
        "SHASUMS512.txt.minisig",
        "install.ps1.minisig",
        "install.ps1.sig",
        "install.sh.minisig",
        "install.sh.sig",
        "v2026.12.22.tar.gz.sig",
    ],
)];

/// Every folder in `tests/release` has settings for a public project, the file
/// names of one of its real releases, and the plan. After an intended change,
/// `UPDATE_PLANS=1 cargo test real_projects` writes the plans anew.
#[test]
fn real_projects() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/release");
    let mut projects: Vec<_> = std::fs::read_dir(&root)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    projects.sort();
    assert!(projects.len() > 10);
    for folder in projects {
        let project = folder.file_name().unwrap().to_str().unwrap();
        let read = |name: &str| {
            std::fs::read_to_string(folder.join(name))
                .unwrap_or_default()
                .replace("\r\n", "\n")
        };
        let assets = read("assets.txt");
        let (heading, assets) = assets.split_once('\n').unwrap();
        let tag = heading.rsplit(' ').next().unwrap();
        let assets: BTreeSet<_> = assets.lines().map(String::from).collect();

        let plan = plan_for(&read("communique.toml"), project, &tag[1..])
            .unwrap_or_else(|err| panic!("{project}: {err:?}"));
        let compared = Comparison::new(&plan, tag, &assets);
        let missing = NOT_COVERED
            .iter()
            .find(|(name, _)| *name == project)
            .map_or(&[][..], |(_, files)| files);
        assert!(compared.added.is_empty(), "{project}: {compared}");
        assert_eq!(compared.missing, missing, "{project}");

        let text = format!("{plan}\n");
        if std::env::var_os("UPDATE_PLANS").is_some() {
            std::fs::write(folder.join("plan.txt"), &text).unwrap();
        }
        assert_eq!(text, read("plan.txt"), "the plan of {project} changed");
    }
}

#[test]
fn a_go_project_builds_everything_in_one_job() {
    let plan = plan(
        r#"
[build.tool]
type = "command"
command = "go build -o {{ out }}/tool{{ exe }} -ldflags '-X main.version={{ version }}'"
jobs = "runner"
runner = "ubuntu-latest"
targets = ["linux-amd64", "darwin-arm64", "windows-amd64"]
env = { GOOS = "{{ os }}", GOARCH = "{{ arch }}" }

[archive.tool]
name = "tool_{{ version }}_{{ os }}_{{ arch }}"
files = ["LICENSE"]

[checksums]
file = "checksums.txt"

[publish.github]
"#,
    );
    assert_eq!(
        names(&plan),
        [
            "tool_1.2.3_linux_amd64.tar.gz",
            "tool_1.2.3_darwin_arm64.tar.gz",
            "tool_1.2.3_windows_amd64.zip",
            "checksums.txt",
            "packslip.sigstore.json",
        ]
    );
    let windows = &plan.builds[2];
    assert_eq!(windows.env["GOOS"], "windows");
    assert_eq!(windows.programs, ["tool.exe"]);
    assert_eq!(
        windows.command.as_ref().unwrap().to_string(),
        "go build -o <out>/tool.exe -ldflags '-X main.version=1.2.3'"
    );
    assert_eq!(plan.matrix.include.len(), 1);
    assert_eq!(plan.matrix.include[0].name, "tool-ubuntu-latest");
    assert_eq!(plan.matrix.include[0].targets.len(), 3);
}

#[test]
fn builds_of_one_archive_share_a_job() {
    let two = |runner: &str| {
        format!(
            r#"
[build.a]
type = "rust"
targets = ["x86_64-unknown-linux-gnu"]
[build.b]
type = "rust"
targets = ["x86_64-unknown-linux-gnu"]
runner = "{runner}"
[archive.both]
builds = ["a", "b"]
[publish.github]
"#
        )
    };
    let together = plan(&two("ubuntu-latest"));
    assert_eq!(together.matrix.include.len(), 1);
    assert_eq!(together.matrix.include[0].builds, ["a", "b"]);
    assert_eq!(together.files[0].contents, ["a", "b"]);
    assert!(message(&two("other")).contains("different runners"));
}

#[test]
fn the_matrix_is_what_github_actions_reads() {
    let plan = plan(
        r#"
[build.tool]
type = "rust"
targets = ["aarch64-unknown-linux-gnu"]
tool = "cross"
[publish]
github = {}
crates-io.packages = ["tool"]
"#,
    );
    let json = serde_json::to_value(&plan).unwrap();
    assert_eq!(
        json["matrix"],
        serde_json::json!({ "include": [
            {
                "name": "tool-aarch64-unknown-linux-gnu",
                "runner": "ubuntu-latest",
                "builds": ["tool"],
                "targets": ["aarch64-unknown-linux-gnu"],
                "tools": ["cross"],
            },
            {
                "name": "crates",
                "runner": "ubuntu-latest",
                "builds": [],
                "targets": [],
                "tools": [],
            },
        ] })
    );
    assert_eq!(json["format"], 0);
}

#[test]
fn steps_are_in_the_order_they_would_run() {
    let text = r#"
[build.tool]
type = "rust"
targets = ["aarch64-apple-darwin"]
[sign.apple]
identity = "Me"
identifier = "me.{{ bin_name }}"
[publish.brew]
type = "command"
command = "brew {{ version }}"
check = "brew --check"
if = "prerelease == ''"
[publish.npm]
type = "command"
command = "npm publish"
when = "before"
[publish.crates-io]
packages = ["tool"]
[publish.github]
[publish.github-action]
actions = ["action.yml"]
major_tag = true
"#;
    let released = plan(text);
    assert_eq!(
        steps(&released),
        [
            "sign.apple",
            "notes",
            "stage",
            "publish.npm",
            "publish.crates-io",
            "publish.github",
            "publish.brew",
            "publish.github-action",
            "finish",
        ]
    );
    assert_eq!(released.warnings.len(), 1, "{:?}", released.warnings);
    assert!(released.warnings[0].contains("publish.npm has no `check`"));
    let shown = released.to_string();
    let last_chance: Vec<_> = shown
        .lines()
        .filter(|line| line.contains("can't be taken back"))
        .collect();
    assert_eq!(last_chance.len(), 1);
    assert!(last_chance[0].contains("publish.npm"));

    let beta = plan_for(&format!("{HEAD}{text}"), "tool", "1.2.3-beta.1").unwrap();
    assert!(beta.prerelease);
    let brew = beta
        .steps
        .iter()
        .find(|s| s.name == "publish.brew")
        .unwrap();
    assert!(!brew.condition.as_ref().unwrap().result);
    assert_eq!(brew.summary, "left out");
}

#[test]
fn files_of_a_build_are_published_when_named() {
    let text = |files: &str| {
        format!(
            r#"
[build.lib]
type = "command"
command = "make"
targets = ["linux-amd64", "darwin-arm64"]
files = ["lib-{{{{ target }}}}.so"]
[publish.github]
files = {files}
"#
        )
    };
    assert_eq!(
        names(&plan(&text("[\"lib\"]"))),
        ["lib-linux-amd64.so", "lib-darwin-arm64.so"]
    );
    assert!(message(&text("[\"lob\"]")).contains("no file \"lob\""));
}

#[test]
fn an_archive_of_other_builds_cannot_take_a_builds_name() {
    let text = r#"
[release]
format = 0
[build.tool]
type = "command"
command = "make tool"
targets = ["linux-amd64"]
bins = ["tool"]
[build.other]
type = "command"
command = "make other"
targets = ["linux-amd64"]
bins = ["other"]
[archive.tool]
builds = ["other"]
"#;
    let error = check(&settings(text).unwrap()).unwrap_err().to_string();
    assert!(error.contains("packs other builds"), "{error}");
    let both = text.replace("builds = [\"other\"]", "builds = [\"other\", \"tool\"]");
    check(&settings(&both).unwrap()).unwrap();
}

#[test]
fn jobs_led_by_one_build_have_different_names() {
    let plan = plan(
        r#"
[build.tool]
type = "command"
command = "make tool"
targets = ["linux-amd64", "linux-arm64", "windows-amd64", "windows-arm64"]
runner = "ubuntu-latest"
bins = ["tool"]
[build.tool-ubuntu-latest]
type = "command"
command = "make other"
targets = ["linux-amd64"]
runner = "ubuntu-latest"
bins = ["other"]
[build.unix]
type = "command"
command = "make unix"
targets = ["linux-amd64", "linux-arm64"]
runner = "ubuntu-latest"
jobs = "runner"
bins = ["unix"]
[build.win]
type = "command"
command = "make win"
targets = ["windows-amd64", "windows-arm64"]
runner = "ubuntu-latest"
jobs = "runner"
bins = ["win"]
[archive.tool]
builds = ["tool", "unix"]
on.windows.format = "zip"
[archive.windows]
builds = ["tool", "win"]
name = "windows-{{ target }}"
"#,
    );
    let names: Vec<_> = plan.matrix.include.iter().map(|job| &job.name).collect();
    let different: BTreeSet<_> = names.iter().collect();
    assert_eq!(names.len(), 3);
    assert_eq!(different.len(), 3, "{names:?}");
    for build in &plan.builds {
        assert!(names.contains(&&build.job), "{}", build.job);
    }
}

const ONE_BUILD: &str = r#"
[build.tool]
type = "command"
command = "make tool"
targets = ["linux-amd64"]
bins = ["tool"]
"#;

#[test]
fn equal_paths_in_an_archive_are_found() {
    for to in ["./tool", ".//tool", "tool/"] {
        let error = message(&format!(
            "{ONE_BUILD}[archive.tool]\nfiles = [{{ from = \"README.md\", to = \"{to}\" }}]\n"
        ));
        assert!(error.contains("would get tool twice"), "{to}: {error}");
    }
}

#[test]
fn an_empty_folder_name_adds_nothing() {
    for dir in ["{{ prerelease }}", "."] {
        let plan = plan(&format!(
            "{ONE_BUILD}[archive.tool]\ndir = \"{dir}\"\n[publish.github]\n"
        ));
        assert_eq!(plan.files[0].contents, ["tool"], "{dir}");
    }
}

#[test]
fn a_bare_program_is_in_no_folder() {
    let plan = plan(&format!(
        "{ONE_BUILD}[archive.tool]\ndir = \"bin\"\nformat = \"binary\"\n[publish.github]\n"
    ));
    assert_eq!(plan.files[0].contents, ["tool"]);
}

#[test]
fn a_bare_program_has_to_be_a_program() {
    let error = message(
        r#"
[build.lib]
type = "command"
command = "make"
targets = ["windows-amd64"]
files = ["libfoo.dll"]
[archive.lib]
format = "binary"
"#,
    );
    assert!(error.contains("archive.lib has none"), "{error}");
}

#[test]
fn two_generated_files_cannot_be_the_same_resource() {
    let error = message(&format!(
        r#"{ONE_BUILD}
[generate.tool]
target = "linux-amd64"
files = {{
  "a.bash" = {{ run = "{{{{ bin }}}} completion bash", resource = "completion/bash" }},
  "b.bash" = {{ run = "{{{{ bin }}}} completion bash", resource = "completion/bash" }},
}}
[publish.github]
"#
    ));
    assert!(error.contains("list completion/bash twice"), "{error}");
}

#[test]
fn a_prerelease_is_not_the_latest() {
    let text = format!("[release]\nformat = 0\n{ONE_BUILD}[publish.github]\nlatest = true\n");
    let step = |version: &str| {
        let release = Release {
            project: "tool".into(),
            version: version.into(),
            tag: format!("v{version}"),
            commit: String::new(),
        };
        Plan::new(&settings(&text).unwrap(), &release, &None)
            .unwrap()
            .to_string()
    };
    assert!(step("1.2.3").contains(", as the latest one,"));
    let plan = step("1.2.3-beta.1");
    assert!(plan.contains(", not as the latest one because"), "{plan}");
    // The setting decides, not the look of the version.
    let text = format!("{HEAD}{ONE_BUILD}[publish.github]\nlatest = true\nprerelease = false\n");
    let plan = plan_for(&text, "tool", "1.2.3-beta.1").unwrap().to_string();
    assert!(plan.contains(", as the latest one,"), "{plan}");
}

#[test]
fn one_file_of_a_build_can_be_published() {
    let text = |files: &str| {
        format!(
            r#"
[build.lib]
type = "command"
command = "make"
targets = ["linux-amd64"]
files = ["tool.h", "tool.so"]
[publish.github]
files = {files}
"#
        )
    };
    assert_eq!(names(&plan(&text("[\"tool.h\"]"))), ["tool.h"]);
    // Naming it twice is no reason to complain.
    for files in ["[\"tool.h\", \"lib\"]", "[\"lib\", \"tool.h\"]"] {
        let planned = plan(&text(files));
        assert_eq!(names(&planned), ["tool.h", "tool.so"], "{files}");
        assert_eq!(planned.files[0].from, "lib");
    }
}

#[test]
fn a_build_hidden_by_another_name_is_unused() {
    let text = |file: &str, publish: &str| {
        format!(
            r#"
[release]
format = 0
[build.tool]
type = "command"
command = "make tool"
targets = ["linux-amd64"]
bins = ["tool"]
[build.lib]
type = "command"
command = "make lib"
targets = ["linux-amd64"]
files = ["{file}"]
[publish.github]
files = ["{publish}"]
"#
        )
    };
    let check = |file, publish| check(&settings(&text(file, publish)).unwrap());
    check("tool.so", "tool.so").unwrap();
    for name in ["archives", "tool"] {
        let error = check(name, name).unwrap_err().to_string();
        assert!(error.contains("nothing uses the results"), "{error}");
    }
}

#[test]
fn tags_of_crates_are_compared_with_the_real_release_tag() {
    let text = |tag: &str| {
        format!(
            r#"
[release]
format = 0
tag = "{tag}"
[publish]
github = {{}}
crates-io.packages = [
  {{ name = "a", tag = "v{{{{ version }}}}" }},
  {{ name = "b", tag = "lib-{{{{ version }}}}" }},
  {{ name = "c", tag = "lib-{{{{ version }}}}" }},
]
"#
        )
    };
    // The versions of `b` and `c` aren't known here, so they may differ.
    check(&settings(&text("tool-{{ version }}")).unwrap()).unwrap();
    // The text around the version is kept as it is.
    check(
        &settings(
            &text("v- {{- version }}")
                .replace("name = \"a\", tag = \"v", "name = \"a\", tag = \"v-"),
        )
        .unwrap(),
    )
    .unwrap();
    let error = check(&settings(&text("v{{ version }}")).unwrap()).unwrap_err();
    assert!(error.to_string().contains("looks like one of the release"));

    let manifest = |version: &str| Manifest {
        version: version.into(),
        publish: true,
    };
    let plan_with = |c: &str| {
        let manifests = [("a", "1.0.0"), ("b", "1.0.0"), ("c", c)]
            .map(|(name, version)| (name.to_string(), manifest(version)));
        let release = Release {
            project: "tool".into(),
            version: "1.0.0".into(),
            tag: "tool-1.0.0".into(),
            commit: String::new(),
        };
        let settings = settings(&text("tool-{{ version }}")).unwrap();
        Plan::new(&settings, &release, &Some(BTreeMap::from(manifests)))
    };
    assert!(plan_with("2.0.0").is_ok());
    let error = plan_with("1.0.0").unwrap_err().to_string();
    assert!(error.contains("used twice"), "{error}");
}

#[test]
fn two_files_with_one_name_are_an_error() {
    let same = message(
        r#"
[build.tool]
type = "rust"
targets = ["x86_64-unknown-linux-gnu", "x86_64-unknown-linux-musl"]
[archive.tool]
name = "tool"
[publish.github]
"#,
    );
    assert!(
        same.contains("two files would be called tool.tar.gz"),
        "{same}"
    );
}

#[test]
fn a_second_build_of_a_program_needs_a_variant() {
    let text = |variant: &str| {
        format!(
            r#"
[build.tool]
type = "rust"
targets = ["x86_64-unknown-linux-gnu"]
[build.tool-lite]
type = "rust"
package = "tool"
bins = ["tool"]
no_default_features = true
targets = ["x86_64-unknown-linux-gnu"]
[archive.tool-lite]
{variant}
[publish.github]
"#
        )
    };
    assert!(message(&text("")).contains("different builds of the same program"));
    let planned = plan(&text("variant = \"lite\""));
    assert_eq!(planned.files[0].variant.as_deref(), Some("lite"));
}

#[test]
fn the_packslip_can_be_turned_off() {
    let planned = plan(
        r#"
[build.tool]
type = "rust"
targets = ["x86_64-unknown-linux-gnu"]
[publish]
github = {}
packslip.enabled = false
"#,
    );
    assert_eq!(names(&planned), ["tool-x86_64-unknown-linux-gnu.tar.gz"]);
}

#[test]
fn builds_that_cannot_link_are_warnings() {
    let planned = plan(
        r#"
[build.tool]
type = "rust"
targets = ["aarch64-unknown-linux-gnu", "x86_64-unknown-linux-gnu"]
[publish.github]
"#,
    );
    assert_eq!(planned.warnings.len(), 1, "{:?}", planned.warnings);
    assert!(planned.warnings[0].contains("Set `tool = \"cross\"`"));
}

#[test]
fn a_comparison_names_both_sides() {
    let planned = plan(
        r#"
[build.tool]
type = "rust"
targets = ["x86_64-unknown-linux-gnu"]
[publish.github]
"#,
    );
    let earlier = ["packslip.sigstore.json", "old.zip"].map(String::from);
    let compared = Comparison::new(&planned, "v1.0.0", &BTreeSet::from(earlier));
    assert!(!compared.is_same());
    assert_eq!(
        compared.to_string(),
        "1 file is in both the plan and v1.0.0\n\n\
         Only in the plan (1)\n  + tool-x86_64-unknown-linux-gnu.tar.gz\n\n\
         Only in the earlier release (1)\n  - old.zip"
    );
}

#[test]
fn examples_in_the_documentation_work() {
    let page = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("docs/guide/release-plan.md"),
    )
    .unwrap()
    .replace("\r\n", "\n");
    let mut tried = 0;
    for example in page.split("```toml\n").skip(1) {
        let example = example.split("```").next().unwrap();
        // The others are parts of a section.
        if example.contains("type = ") {
            let head = if example.contains("format = 0") {
                ""
            } else {
                HEAD
            };
            if let Err(err) = plan_for(&format!("{head}{example}"), "mytool", "1.2.3") {
                panic!("{err:?}\n{example}");
            }
            tried += 1;
        }
    }
    assert_eq!(tried, 3);
}
