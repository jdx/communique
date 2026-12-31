use super::*;
use crate::test_helpers::TempRepo;

const CONFIG: &str = r#"
[release]
format = 0
tag = "tool-{{ version }}"

[build.tool]
type = "rust"
targets = ["x86_64-unknown-linux-gnu"]

[publish]
github = {}
crates-io.packages = ["tool", { name = "lib", tag = "lib-{{ version }}" }]
"#;

fn repo(config: &str) -> TempRepo {
    let repo = TempRepo::new();
    repo.write_file("communique.toml", config);
    repo.write_file(
        "Cargo.toml",
        "[workspace]\nmembers = [\"lib\"]\n[workspace.package]\nversion = \"0.4.0\"\n\
         [package]\nname = \"tool\"\nversion = \"2.0.0\"\n",
    );
    repo.write_file(
        "lib/Cargo.toml",
        "[package]\nname = \"lib\"\nversion.workspace = true\n",
    );
    repo.write_file(
        "tests/data/Cargo.toml",
        "[package]\nname = \"tool\"\nversion = \"9.9.9\"\npublish = false\n",
    );
    repo.commit("init");
    repo
}

fn load(repo: &TempRepo) -> Checkout {
    Checkout::load_from(repo.path().to_path_buf(), None).unwrap()
}

fn error(config: &str) -> String {
    let repo = repo(config);
    match Checkout::load_from(repo.path().to_path_buf(), None) {
        Ok(checkout) => checkout
            .plan(&checkout.release(Some("1.0.0")).unwrap())
            .unwrap_err()
            .to_string(),
        Err(err) => err.to_string(),
    }
}

fn switch(repo: &TempRepo, branch: &str) {
    git(repo.path(), &["checkout", "-q", "-b", branch])
        .unwrap()
        .unwrap();
}

#[test]
fn the_version_comes_from_the_argument_the_branch_or_the_last_tag() {
    let repo = repo(CONFIG);
    let version = |name: Option<&str>| load(&repo).release(name).unwrap().version;
    assert_eq!(version(None), "0.0.0-dev");
    repo.tag("tool-1.9.0");
    repo.tag("tool-1.10.0");
    repo.tag("other-7.0.0");
    assert_eq!(version(None), "1.10.0-dev");
    switch(&repo, "release/1.11.0");
    assert_eq!(version(None), "1.11.0");
    assert_eq!(version(Some("3.0.0")), "3.0.0");
    assert_eq!(version(Some("tool-3.0.0")), "3.0.0");
    let checkout = load(&repo);
    assert_eq!(checkout.release(None).unwrap().tag, "tool-1.11.0");
    assert!(checkout.release(Some("latest")).is_err());
}

#[test]
fn crates_have_the_versions_of_their_manifests() {
    let repo = repo(CONFIG);
    let checkout = load(&repo);
    let plan = checkout
        .plan(&checkout.release(Some("2.0.0")).unwrap())
        .unwrap();
    let crates: Vec<_> = plan
        .crates
        .iter()
        .map(|c| (c.name.as_str(), c.version.as_deref(), c.tag.as_deref()))
        .collect();
    assert_eq!(
        crates,
        [
            ("tool", Some("2.0.0"), None),
            ("lib", Some("0.4.0"), Some("lib-0.4.0")),
        ]
    );
}

#[test]
fn a_plan_changes_nothing() {
    let repo = repo(CONFIG);
    let state = || {
        git(repo.path(), &["status", "--porcelain", "--ignored"])
            .unwrap()
            .unwrap()
            + &git(repo.path(), &["show-ref", "--head"]).unwrap().unwrap()
    };
    let before = state();
    let checkout = load(&repo);
    checkout.plan(&checkout.release(None).unwrap()).unwrap();
    assert_eq!(state(), before);
}

#[test]
fn unknown_crates_and_files_are_errors() {
    let unknown = error(&CONFIG.replace("\"tool\", {", "\"tol\", {"));
    assert!(unknown.contains("no crate named tol"), "{unknown}");
    let footer = error(&format!("{CONFIG}[notes]\nfooter = \"FOOTER.md\"\n"));
    assert!(footer.contains("\"FOOTER.md\" doesn't exist"), "{footer}");
    let notes = error(&format!(
        "{CONFIG}[notes]\nsource = \"file\"\nfile = \"NOTES.md\"\n"
    ));
    assert!(notes.contains("\"NOTES.md\" doesn't exist"), "{notes}");
}

#[test]
fn a_file_without_format_says_what_to_add() {
    let error = error("[release]\nchecks = [\"test\"]\n");
    assert!(
        error.contains("Add `format = 0` under [release]"),
        "{error}"
    );
}

#[test]
fn a_crate_for_another_registry_is_an_error() {
    for (registries, allowed) in [("\"private\"", false), ("\"private\", \"crates-io\"", true)] {
        let repo = repo(CONFIG);
        repo.write_file(
            "lib/Cargo.toml",
            &format!("[package]\nname = \"lib\"\nversion = \"1.0.0\"\npublish = [{registries}]\n"),
        );
        let checkout = load(&repo);
        let plan = checkout.plan(&checkout.release(Some("2.0.0")).unwrap());
        assert_eq!(plan.is_ok(), allowed, "{registries}");
    }
}

#[test]
fn workspace_members_win_over_other_crates_with_their_name() {
    let repo = repo(CONFIG);
    let crate_of = |version: &str| {
        format!(
            "[package]\nname = \"lib\"\nversion = \"{version}\"\npublish = {}\n",
            version != "0.0.1"
        )
    };
    repo.write_file(
        "Cargo.toml",
        "[workspace]\nmembers = [\"./crates/*/lib\"]\nexclude = [\"fixtures\"]\n\
         [package]\nname = \"tool\"\nversion = \"2.0.0\"\n",
    );
    repo.write_file("crates/deep/lib/Cargo.toml", &crate_of("3.0.0"));
    repo.write_file("fixtures/Cargo.toml", &crate_of("0.0.1"));
    repo.write_file("other/Cargo.toml", &crate_of("0.0.1"));
    git(repo.path(), &["rm", "-q", "--cached", "lib/Cargo.toml"])
        .unwrap()
        .unwrap();
    git(repo.path(), &["add", "crates", "fixtures", "other"])
        .unwrap()
        .unwrap();
    let checkout = load(&repo);
    let plan = checkout
        .plan(&checkout.release(Some("2.0.0")).unwrap())
        .unwrap();
    let lib = plan.crates.iter().find(|c| c.name == "lib").unwrap();
    assert_eq!(lib.version.as_deref(), Some("3.0.0"));
}

#[test]
fn a_workspace_of_a_test_does_not_win_over_the_root_crate() {
    let repo = repo(CONFIG);
    repo.write_file(
        "Cargo.toml",
        "[package]\nname = \"tool\"\nversion = \"2.0.0\"\n",
    );
    repo.write_file(
        "lib/Cargo.toml",
        "[package]\nname = \"lib\"\nversion = \"3.0.0\"\n",
    );
    repo.write_file(
        "tests/data/Cargo.toml",
        "[workspace]\n[package]\nname = \"tool\"\nversion = \"9.9.9\"\npublish = false\n",
    );
    let checkout = load(&repo);
    let plan = checkout
        .plan(&checkout.release(Some("2.0.0")).unwrap())
        .unwrap();
    assert_eq!(plan.crates[0].version.as_deref(), Some("2.0.0"));
}

#[test]
fn a_workspace_can_be_in_a_folder() {
    let repo = repo(
        &CONFIG
            .replace("\"tool\", {", "{")
            .replace("build.tool", "build.lib"),
    );
    git(
        repo.path(),
        &["rm", "-q", "-r", "--cached", "Cargo.toml", "lib", "tests"],
    )
    .unwrap()
    .unwrap();
    repo.write_file(
        "rust/Cargo.toml",
        "[workspace]\nmembers = [\"crates/deep/*\"]\n",
    );
    let lib = |version: &str| format!("[package]\nname = \"lib\"\nversion = \"{version}\"\n");
    repo.write_file("rust/crates/deep/lib/Cargo.toml", &lib("3.0.0"));
    repo.write_file("rust/data/Cargo.toml", &lib("0.0.1"));
    git(repo.path(), &["add", "rust"]).unwrap().unwrap();
    let checkout = load(&repo);
    let plan = checkout
        .plan(&checkout.release(Some("2.0.0")).unwrap())
        .unwrap();
    assert_eq!(plan.crates[0].version.as_deref(), Some("3.0.0"));
}

#[test]
fn a_crate_can_name_its_workspace() {
    let repo = repo(
        &CONFIG
            .replace("\"tool\", {", "{")
            .replace("build.tool", "build.lib"),
    );
    git(
        repo.path(),
        &["rm", "-q", "-r", "--cached", "Cargo.toml", "tests"],
    )
    .unwrap()
    .unwrap();
    repo.write_file(
        "lib/Cargo.toml",
        "[package]\nname = \"lib\"\nworkspace = \"../app\"\nversion.workspace = true\n\
         publish.workspace = true\n",
    );
    for publish in [true, false] {
        repo.write_file(
            "app/Cargo.toml",
            &format!(
                "[workspace]\nmembers = [\"../lib\"]\n\
                 [workspace.package]\nversion = \"1.0.0\"\npublish = {publish}\n"
            ),
        );
        git(repo.path(), &["add", "app", "lib"]).unwrap().unwrap();
        let checkout = load(&repo);
        let plan = checkout.plan(&checkout.release(Some("2.0.0")).unwrap());
        assert_eq!(plan.is_ok(), publish);
        if let Ok(plan) = plan {
            assert_eq!(plan.crates[0].version.as_deref(), Some("1.0.0"));
        }
    }
}

#[test]
fn paths_in_manifests_are_read_alike() {
    for (folder, path, expected) in [
        ("crates/lib", "../..", ""),
        ("", "./crates/*", "crates/*"),
        ("app/", "../lib", "lib"),
    ] {
        assert_eq!(cargo_path(folder, path), expected);
    }
    let expected = if cfg!(windows) {
        ""
    } else {
        r"crates/lib/..\.."
    };
    assert_eq!(cargo_path("crates/lib", r"..\.."), expected);
}

#[test]
fn an_absolute_workspace_is_looked_for_above() {
    let repo = repo(CONFIG);
    repo.write_file(
        "lib/Cargo.toml",
        &format!(
            "[package]\nname = \"lib\"\nworkspace = '{}'\nversion.workspace = true\n",
            repo.path().display()
        ),
    );
    let checkout = load(&repo);
    let plan = checkout
        .plan(&checkout.release(Some("2.0.0")).unwrap())
        .unwrap();
    assert_eq!(plan.crates[1].version.as_deref(), Some("0.4.0"));
}
