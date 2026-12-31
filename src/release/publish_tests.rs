//! Tests of `release publish` against a GitHub and a crates.io that remember
//! what was done to them. cargo is real, except for the upload.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};

use base64::Engine;
use serde_json::{Value, json};
use wiremock::matchers::any;
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

use super::crates::Cargo;
use super::draft::Packslip;
use super::files::sha256;
use super::publish::publish_with;
use super::*;
use crate::stand_in;

pub(super) const SIGNER: &str = ".github/workflows/release.yml@refs/heads/main";

#[derive(Default)]
pub(super) struct State {
    /// Where the release branch is, if it exists.
    pub(super) branch: Option<String>,
    pub(super) tags: BTreeMap<String, String>,
    pub(super) releases: Vec<Value>,
    contents: BTreeMap<u64, Vec<u8>>,
    /// Requests that changed something.
    pub(super) writes: Vec<String>,
    /// The commit that `refs/communique/publishing/1.1.0` names.
    marker: Option<String>,
    marker_writes: Vec<String>,
    refuse_the_marker: bool,
    /// `release start` replaces the branch just before the marker is there.
    replace_the_branch_meanwhile: bool,
    url: String,
    /// Uploads that fail before one works. Each leaves a part of the file.
    pub(super) broken_uploads: usize,
    /// Refuses uploads after this many.
    pub(super) upload_limit: Option<usize>,
    /// GitHub gets other bytes than were sent.
    pub(super) damage_uploads: bool,
    refuse_publishing: bool,
    /// Publishes the release, but answers with an error.
    lose_the_answer: bool,
    crates_io_is_down: bool,
    /// Another job changes a file of the draft once a crate is out.
    replace_a_file_meanwhile: bool,
    /// Somebody gives the draft another tag once a crate or a file is out.
    pub(super) rename_meanwhile: bool,
    /// Somebody makes the tag on another commit once a crate is out.
    tag_meanwhile: bool,
    /// Somebody publishes the draft by hand once a crate is out.
    publish_meanwhile: bool,
    /// Version 1.2.0 comes out right before a tag moves.
    newer_release_meanwhile: bool,
    /// Publishes the release, but the answer breaks off.
    cut_the_answer: bool,
    /// Refuses to publish the release and to show it afterwards.
    refuse_everything: bool,
    /// Can't be asked anymore once a crate is out.
    crates_io_breaks: bool,
    /// Somebody else publishes the second crate once the first one is out.
    other_crate_meanwhile: bool,
    /// The tag can't be read once the release is public.
    hide_the_tag: bool,
    /// Makes the draft, but answers with an error.
    pub(super) lose_the_new_draft: bool,
    /// Something else makes a draft with the same tag right after ours.
    pub(super) add_a_draft_meanwhile: bool,
}

impl State {
    fn add_release(&mut self, tag: &str, commit: &str, draft: bool) {
        self.tags.insert(tag.into(), commit.into());
        let prerelease = tag.contains('-');
        let id = 200 + self.releases.len();
        self.releases
            .push(json!({"id": id, "tag_name": tag, "draft": draft, "prerelease": prerelease}));
    }
}

#[derive(Clone, Default)]
pub(super) struct Server(pub(super) Arc<Mutex<State>>);

fn answer(status: u16, body: Value) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_json(body)
}

struct Responder {
    state: Server,
    /// One file for each crate on crates.io, with its checksum.
    registry: PathBuf,
}

impl Respond for Responder {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let mut state = self.state.0.lock().unwrap();
        let path = request.url.path().to_string();
        let method = request.method.as_str();
        let missing = || answer(404, json!({"message": "Not Found"}));
        if let Some(krate) = path.strip_prefix("/api/v1/crates/") {
            let one_is_out = self.registry.join("one-1.1.0").exists();
            if state.crates_io_is_down || state.crates_io_breaks && one_is_out {
                return answer(403, json!({}));
            }
            if state.other_crate_meanwhile && one_is_out && krate.starts_with("two/") {
                return answer(200, json!({"version": {"checksum": "0".repeat(64)}}));
            }
            return match std::fs::read_to_string(self.registry.join(krate.replace('/', "-"))) {
                Ok(sum) => answer(200, json!({"version": {"checksum": sum.trim()}})),
                Err(_) => missing(),
            };
        }
        if let Some(id) = path.strip_prefix("/upload/") {
            return upload(&mut state, id.parse().unwrap(), request);
        }
        let path = path.strip_prefix("/repos/o/r").unwrap();
        if let Some(name) = path.strip_prefix("/git/refs/tags/") {
            assert_eq!(method, "PATCH");
            let body: Value = request.body_json().unwrap();
            let sha = body["sha"].as_str().unwrap().to_string();
            state.writes.push(format!("{method} {path}"));
            if std::mem::take(&mut state.newer_release_meanwhile) {
                state.add_release("v1.2.0", &"d".repeat(40), false);
            }
            *state.tags.get_mut(name).unwrap() = sha;
            return answer(200, body);
        }
        let body = request.body_json::<Value>().unwrap_or_default();
        if path == "/git/refs"
            && let Some(name) = body["ref"].as_str().unwrap().strip_prefix("refs/tags/")
        {
            state.writes.push(format!("{method} {name}"));
            let sha = body["sha"].as_str().unwrap().to_string();
            state.tags.insert(name.into(), sha);
            return answer(201, body);
        }
        if path == "/git/refs" || path.ends_with("/communique/publishing/1.1.0") {
            return marker(&mut state, request, method);
        }
        if method != "GET" {
            state.writes.push(format!("{method} {path}"));
        }
        if let Some(name) = path.strip_prefix("/git/ref/heads/") {
            assert_eq!(name, "release/1.1.0");
            return match &state.branch {
                Some(sha) => answer(200, json!({"object": {"sha": sha}})),
                None => missing(),
            };
        }
        if let Some(name) = path
            .strip_prefix("/git/ref/tags/")
            .or_else(|| path.strip_prefix("/commits/refs%2Ftags%2F"))
            .or_else(|| path.strip_prefix("/commits/refs/tags/"))
        {
            if state.hide_the_tag && !state.writes.is_empty() {
                return answer(403, json!({}));
            }
            return match state.tags.get(name) {
                Some(sha) => answer(200, json!({"sha": sha, "object": {"sha": sha}})),
                None => missing(),
            };
        }
        if let Some(id) = path.strip_prefix("/releases/assets/") {
            if method == "DELETE" {
                let id: u64 = id.parse().unwrap();
                for release in &mut state.releases {
                    let assets = release["assets"].as_array_mut().unwrap();
                    assets.retain(|a| a["id"] != id);
                }
                return ResponseTemplate::new(204);
            }
            return ResponseTemplate::new(200)
                .set_body_bytes(state.contents[&id.parse::<u64>().unwrap()].clone());
        }
        if path == "/releases" {
            if method == "GET" {
                return answer(200, json!(state.releases));
            }
            let mut release: Value = request.body_json().unwrap();
            let id = 100 + state.releases.len();
            release["id"] = json!(id);
            release["html_url"] = json!(format!("https://github.com/o/r/releases/{id}"));
            release["assets"] = json!([]);
            release["upload_url"] = json!(format!("{}/upload/{id}{{?name,label}}", state.url));
            state.releases.push(release.clone());
            if state.add_a_draft_meanwhile {
                let mut other = release.clone();
                other["id"] = json!(999);
                state.releases.push(other);
            }
            if state.lose_the_new_draft {
                return answer(502, Value::Null);
            }
            return answer(201, release);
        }
        let id: u64 = path.strip_prefix("/releases/").unwrap().parse().unwrap();
        let index = state.releases.iter().position(|r| r["id"] == id).unwrap();
        if method == "GET" {
            let crates_are_out = self.registry.join("one-1.1.0").exists();
            if state.replace_a_file_meanwhile && crates_are_out {
                state.releases[index]["assets"][0]["digest"] = json!("sha256:0");
            }
            if state.refuse_everything && !state.writes.is_empty() {
                return answer(403, json!({}));
            }
            if state.publish_meanwhile && crates_are_out {
                let commit = state.releases[index]["target_commitish"].clone();
                let commit = commit.as_str().unwrap().to_string();
                state.tags.insert("v1.1.0".into(), commit);
                state.releases[index]["draft"] = json!(false);
            }
            if state.tag_meanwhile && crates_are_out {
                state.tags.insert("v1.1.0".into(), "c".repeat(40));
            }
            if state.rename_meanwhile && crates_are_out {
                state.releases[index]["tag_name"] = json!("v9.9.9");
            }
            return answer(200, state.releases[index].clone());
        }
        if method == "DELETE" {
            state.releases.remove(index);
            return ResponseTemplate::new(204);
        }
        assert_eq!(method, "PATCH");
        if state.refuse_publishing || state.refuse_everything {
            return answer(422, json!({"message": "Repository rule violations"}));
        }
        let changes: Value = request.body_json().unwrap();
        for (key, value) in changes.as_object().unwrap() {
            state.releases[index][key] = value.clone();
        }
        let tag = changes["tag_name"].as_str().unwrap().to_string();
        let commit = changes["target_commitish"].as_str().unwrap().to_string();
        // GitHub keeps a tag that exists.
        state.tags.entry(tag).or_insert(commit);
        if state.cut_the_answer {
            return ResponseTemplate::new(200).set_body_string("{\"id\": 7,");
        }
        if state.lose_the_answer {
            return answer(504, Value::Null);
        }
        answer(200, state.releases[index].clone())
    }
}

fn upload(state: &mut State, release: u64, request: &Request) -> ResponseTemplate {
    let name = request.url.query_pairs().next().unwrap().1.into_owned();
    state.writes.push(format!("upload {name}"));
    let broken = state.broken_uploads > 0;
    state.broken_uploads = state.broken_uploads.saturating_sub(1);
    let id = 1000 + state.writes.len();
    if state.rename_meanwhile {
        let release = state.releases.iter_mut().find(|r| r["id"] == release);
        release.unwrap()["tag_name"] = json!("v9.9.9");
    }
    let mut content = request.body.clone();
    if state.damage_uploads {
        content.push(0);
    }
    let assets = state
        .releases
        .iter_mut()
        .find(|r| r["id"] == release)
        .unwrap()["assets"]
        .as_array_mut()
        .unwrap();
    if state
        .upload_limit
        .is_some_and(|limit| assets.len() >= limit)
    {
        return answer(403, json!({"message": "Forbidden"}));
    }
    if assets.iter().any(|a| a["name"] == name.as_str()) {
        return answer(422, json!({"errors": [{"message": "already_exists"}]}));
    }
    let asset = json!({"id": id, "name": name,
        "state": if broken { "starter" } else { "uploaded" },
        "digest": format!("sha256:{}", sha256(&content))});
    assets.push(asset.clone());
    state.contents.insert(id as u64, content);
    if broken {
        return answer(502, Value::Null);
    }
    answer(201, asset)
}

pub(super) fn marker(state: &mut State, request: &Request, method: &str) -> ResponseTemplate {
    if method != "GET" {
        state.marker_writes.push(method.into());
    }
    match method {
        "GET" => match &state.marker {
            Some(sha) => answer(200, json!({"object": {"sha": sha}})),
            None => answer(404, json!({"message": "Not Found"})),
        },
        "POST" if state.refuse_the_marker => answer(403, json!({"message": "Forbidden"})),
        "POST" if state.marker.is_some() => {
            answer(422, json!({"message": "Reference already exists"}))
        }
        "POST" => {
            let body: Value = request.body_json().unwrap();
            assert_eq!(body["ref"], "refs/communique/publishing/1.1.0");
            state.marker = body["sha"].as_str().map(String::from);
            if state.replace_the_branch_meanwhile {
                state.branch = Some("b".repeat(40));
            }
            answer(201, body)
        }
        "DELETE" => {
            assert!(
                request
                    .url
                    .path()
                    .ends_with("/git/refs/communique/publishing/1.1.0")
            );
            assert!(state.marker.take().is_some(), "it has to exist");
            ResponseTemplate::new(204)
        }
        _ => unreachable!(),
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(["-c", "user.name=T", "-c", "user.email=t@example.com"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap().trim().to_string()
}

pub(super) struct Fixture {
    pub(super) dir: tempfile::TempDir,
    server: MockServer,
    state: Server,
    pub(super) commit: String,
    pub(super) options: PublishOptions,
    moving_tags: Vec<String>,
}

impl Fixture {
    /// Two crates that were compiled, and nothing on GitHub but the branch.
    pub(super) async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for folder in ["registry", "work", "work/one/src", "work/two/src"] {
            std::fs::create_dir_all(root.join(folder)).unwrap();
        }
        let work = root.join("work");
        std::fs::write(
            work.join("Cargo.toml"),
            "[workspace]\nmembers = [\"one\", \"two\"]\nresolver = \"3\"\n",
        )
        .unwrap();
        for (name, version) in [("one", "1.1.0"), ("two", "0.3.0")] {
            std::fs::write(
                work.join(name).join("Cargo.toml"),
                format!(
                    "[package]\nname = \"{name}\"\nversion = \"{version}\"\nedition = \"2024\"\n\
                     description = \"x\"\nlicense = \"MIT\"\n"
                ),
            )
            .unwrap();
            // Proves that nothing is compiled: this build script can't be.
            std::fs::write(work.join(name).join("build.rs"), "not rust").unwrap();
            std::fs::write(work.join(name).join("src/lib.rs"), "").unwrap();
        }
        std::fs::write(work.join(".gitignore"), "/target\n").unwrap();
        let cargo = |args: &[&str]| {
            let output = Command::new("cargo")
                .args(args)
                .env_remove("CARGO_TARGET_DIR")
                .current_dir(&work)
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
        };
        cargo(&["generate-lockfile", "--offline"]);
        git(&work, &["init", "-q"]);
        git(&work, &["add", "-A"]);
        git(&work, &["commit", "-q", "-m", "chore: release 1.1.0"]);
        let commit = git(&work, &["rev-parse", "HEAD"]);
        cargo(&[
            "package",
            "--workspace",
            "--no-verify",
            "--target-dir",
            "target",
        ]);
        let sums: String = ["one-1.1.0", "two-0.3.0"]
            .map(|name| {
                let file = work.join(format!("target/package/{name}.crate"));
                format!("{}  {name}.crate\n", sha256(&std::fs::read(file).unwrap()))
            })
            .concat();
        std::fs::write(root.join("crates.txt"), sums).unwrap();
        // Uploads by writing the checksum down. `limit` stops it halfway.
        let stub = format!(
            r#"#!/bin/bash
[[ $1 == publish ]] || exec cargo "$@"
cd '{root}'
echo "$@" >> publish.log
limit=$(cat limit 2>/dev/null || echo 9)
while (($#)); do
  if [[ $1 == --package ]]; then
    ((limit-- > 0)) || {{ echo "error: the registry is busy" >&2; exit 101; }}
    line=$(grep "  $2-" crates.txt)
    file=${{line#*  }}
    echo "${{line%% *}}" > "registry/${{file%.crate}}"
    shift
  fi
  shift
done
[[ ! -e fail-anyway ]] || exit 101
"#,
            root = root.display()
        );
        stand_in::write(&root.join("cargo"), &stub);
        // Accepts a packslip if it is asked for the right signer.
        stand_in::write(
            &root.join("packslip"),
            &format!(
                "#!/bin/bash\n[[ \" $* \" == *' --identity https://github.com/o/r/{SIGNER} '* ]] \
                 || {{ echo 'identity mismatch' >&2; exit 1; }}\n"
            ),
        );

        let state = Server::default();
        state.0.lock().unwrap().branch = Some(commit.clone());
        let server = MockServer::start().await;
        state.0.lock().unwrap().url = server.uri();
        Mock::given(any())
            .respond_with(Responder {
                state: state.clone(),
                registry: root.join("registry"),
            })
            .mount(&server)
            .await;
        let options = PublishOptions {
            release: "release/1.1.0".into(),
            commit: commit.clone(),
            crates: Some(root.join("crates.txt")),
            ..Default::default()
        };
        Self {
            dir,
            server,
            state,
            commit,
            options,
            moving_tags: Vec::new(),
        }
    }

    pub(super) fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.0.lock().unwrap()
    }

    pub(super) fn write(&self, name: &str, text: &str) -> PathBuf {
        let path = self.dir.path().join(name);
        std::fs::write(&path, text).unwrap();
        path
    }

    pub(super) fn packslip_for(&self, commit: &str, archive: &[u8]) -> Vec<u8> {
        let statement = json!({
            "subject": [{"name": "tool.tar.gz", "digest": {"sha256": sha256(archive)}}],
            "predicate": {"source": {"commit": commit, "tag": "v1.1.0"}},
        });
        let payload = base64::engine::general_purpose::STANDARD
            .encode(serde_json::to_vec(&statement).unwrap());
        serde_json::to_vec(&json!({"dsseEnvelope": {"payload": payload}})).unwrap()
    }

    /// A draft with an archive and its packslip, as `options` expect it.
    fn with_draft(mut self, packslip: Vec<u8>) -> Self {
        let files = [
            ("tool.tar.gz", b"archive".to_vec()),
            ("packslip.sigstore.json", packslip),
        ];
        let mut assets = Vec::new();
        let mut list = String::new();
        for (id, (name, content)) in files.into_iter().enumerate() {
            let sum = sha256(&content);
            assets.push(json!({"id": id, "name": name, "state": "uploaded",
                "digest": format!("sha256:{sum}")}));
            list.push_str(&format!("{sum}  {name}\n"));
            self.state().contents.insert(id as u64, content);
        }
        self.state().releases.push(json!({
            "id": 7, "tag_name": "v1.1.0", "draft": true, "target_commitish": self.commit,
            "html_url": "https://github.com/o/r/releases/7", "name": "v1.1.0", "body": "Notes",
            "assets": assets}));
        self.options.files = Some(self.write("files.txt", &list));
        self.options.signer = Some(SIGNER.into());
        self
    }

    async fn ready() -> Self {
        let f = Self::new().await;
        let packslip = f.packslip_for(&f.commit, b"archive");
        f.with_draft(packslip)
    }

    pub(super) fn access(&self) -> Access {
        Access {
            forge: forge::Repo::github("o/r"),
            config: ReleaseConfig {
                moving_tags: self.moving_tags.clone(),
                ..Default::default()
            },
            api: GitHubClient::with_base_url("t".into(), "o/r", self.server.uri()).unwrap(),
            root: self.dir.path().join("work"),
            token: "t".into(),
        }
    }

    pub(super) fn packslip(&self, signer: &Option<String>) -> Result<Packslip> {
        let packslip = Packslip::new("o/r".into(), signer.clone())?;
        Ok(packslip.with_program(self.dir.path().join("packslip")))
    }

    pub(super) async fn publish(&self) -> Result<Outcome> {
        let root = self.dir.path();
        let access = self.access();
        let cargo = Cargo::for_test(root.join("work"), root.join("cargo"), self.server.uri());
        let packslip = self.packslip(&self.options.signer)?;
        publish_with(&access, &self.options, &cargo, &packslip).await
    }

    /// Publishing has to fail and leave everything as it is.
    async fn refuses(&self, reason: &str) {
        let err = self.publish().await.unwrap_err().to_string();
        assert!(err.contains(reason), "{err}");
        assert_eq!(self.state().writes, Vec::<String>::new());
        assert_eq!(self.state().marker_writes, Vec::<String>::new());
        assert_eq!(self.uploads(), 0);
    }

    fn uploads(&self) -> usize {
        std::fs::read_to_string(self.dir.path().join("publish.log"))
            .unwrap_or_default()
            .lines()
            .count()
    }

    fn on_crates_io(&self) -> Vec<String> {
        let mut names: Vec<_> = std::fs::read_dir(self.dir.path().join("registry"))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }
}

#[tokio::test]
async fn publishes_the_crates_and_then_the_draft() {
    let f = Fixture::ready().await;
    let outcome = f.publish().await.unwrap();
    assert_eq!(outcome.status, Status::Published);
    assert_eq!(outcome.missing_crates.unwrap(), ["one", "two"]);
    assert_eq!(f.on_crates_io(), ["one-1.1.0", "two-0.3.0"]);
    let log = std::fs::read_to_string(f.dir.path().join("publish.log")).unwrap();
    assert!(
        log.starts_with("publish --locked --no-verify --registry crates-io "),
        "{log}"
    );
    let state = f.state();
    assert_eq!(state.writes, ["PATCH /releases/7"]);
    assert_eq!(state.tags["v1.1.0"], f.commit);
    let release = &state.releases[0];
    assert_eq!(release["draft"], false);
    assert_eq!(release["prerelease"], false);
    assert_eq!(release["make_latest"], "legacy");
    assert_eq!(release["body"], "Notes");
}

#[tokio::test]
async fn moving_tags_follow_the_newest_release() {
    let mut f = Fixture::ready().await;
    f.moving_tags = vec!["v{major}".into(), "x{major}".into(), "latest".into()];
    let old = "b".repeat(40);
    for tag in ["v1", "latest"] {
        f.state().tags.insert(tag.into(), old.clone());
    }
    for tag in ["v1.0.9", "v2.0.0", "v1.2.0-rc.1", "other-v1.9.0"] {
        f.state().add_release(tag, &old, false);
    }
    // Nobody may get these from a tag that moves: they aren't public.
    f.state().tags.insert("v1.8.0".into(), old.clone());
    f.state().add_release("v1.9.0", &old, true);
    let outcome = f.publish().await.unwrap();
    assert!(
        outcome.message.contains("The tag v1 is at v1.1.0"),
        "{}",
        outcome.message
    );
    assert!(
        outcome.message.contains("latest is at a newer"),
        "{}",
        outcome.message
    );
    assert_eq!(
        f.state().writes,
        ["PATCH /releases/7", "PATCH /git/refs/tags/v1", "POST x1"]
    );
    assert_eq!(f.state().tags["v1"], f.commit);
    assert_eq!(f.state().tags["x1"], f.commit);
    assert_eq!(f.state().tags["latest"], old);

    // A repeated run finishes what is missing, and changes nothing else.
    f.state().writes.clear();
    f.state().tags.insert("v1".into(), old.clone());
    f.publish().await.unwrap();
    assert_eq!(f.state().writes, ["PATCH /git/refs/tags/v1"]);

    // A newer release that comes out at the same time gets the tag in the end.
    f.state().writes.clear();
    f.state().tags.insert("v1".into(), old.clone());
    f.state().newer_release_meanwhile = true;
    f.publish().await.unwrap();
    let [v1, x1] = ["PATCH /git/refs/tags/v1", "PATCH /git/refs/tags/x1"];
    assert_eq!(f.state().writes, [v1, v1, x1]);
    assert_eq!(f.state().tags["v1"], "d".repeat(40));

    // Repeating the older one changes nothing, and repairs what a failed run left.
    f.state().writes.clear();
    f.publish().await.unwrap();
    assert_eq!(f.state().writes, Vec::<String>::new());
    f.state().tags.insert("v1".into(), old);
    f.publish().await.unwrap();
    assert_eq!(f.state().tags["v1"], "d".repeat(40));
}

#[tokio::test]
async fn a_release_that_became_a_prerelease_moves_no_tags() {
    let mut f = Fixture::ready().await;
    f.publish().await.unwrap();
    f.moving_tags = vec!["v{major}".into()];
    f.state().tags.insert("v1".into(), "b".repeat(40));
    f.state().writes.clear();
    for release in &mut f.state().releases {
        release["prerelease"] = json!(true);
    }
    f.publish().await.unwrap();
    assert_eq!(f.state().writes, Vec::<String>::new());
}

#[test]
fn every_name_of_a_moving_tag_is_checked() {
    let config = ReleaseConfig {
        format: Some(0),
        tag: Some("v{version}".into()),
        ..Default::default()
    };
    let template = "{% if major == '1' %}latest{% else %}v2.0.0{% endif %}";
    assert_eq!(config.moving_tag(template, "1.2.3").unwrap(), "latest");
    let err = config.moving_tag(template, "2.1.0").unwrap_err();
    assert!(
        err.to_string().contains("For 2.1.0 it is 'v2.0.0'"),
        "{err}"
    );
}

#[test]
fn moving_tags_are_recognized() {
    let is_moving = |template: &str, tag: &str| {
        let config = ReleaseConfig {
            tag: Some("action-v{version}".into()),
            moving_tags: vec![template.into()],
            ..Default::default()
        };
        config.is_moving_tag(tag)
    };
    for (template, tag, expected) in [
        ("v{major}", "v12", true),
        ("v{major}", "v1.2", false),
        ("v{major}", "x1", false),
        ("v{major}0", "v10", true),
        ("v{major}0", "v12", false),
        ("node20-{major}", "node20-3", true),
        ("2{major}4", "2104", true),
        ("latest", "latest", true),
        ("latest", "v1", false),
    ] {
        assert_eq!(is_moving(template, tag), expected, "{template} {tag}");
    }
}

#[test]
fn moving_tags_are_checked() {
    let check = |tags: &[&str]| {
        let config = ReleaseConfig {
            moving_tags: tags.iter().map(|t| t.to_string()).collect(),
            ..Default::default()
        };
        config.validate()
    };
    check(&["v{major}", "latest"]).unwrap();
    for wrong in [
        "",
        "v{version}",
        "v{major}.2",
        "v{major}.{minor}",
        "a b",
        "v{major}.lock",
        "v..{major}",
        "-v{major}",
        "x//{major}",
        "v{major}.",
    ] {
        assert!(check(&[wrong]).is_err(), "{wrong}");
    }
}

#[tokio::test]
async fn a_second_run_changes_nothing() {
    let f = Fixture::ready().await;
    f.publish().await.unwrap();
    // Resolving a conflict has moved the branch since.
    f.state().branch = Some("b".repeat(40));
    f.state().writes.clear();
    let outcome = f.publish().await.unwrap();
    assert_eq!(outcome.status, Status::AlreadyPublished);
    assert_eq!(outcome.missing_crates.unwrap(), Vec::<String>::new());
    assert!(f.state().writes.is_empty());
    assert_eq!(f.uploads(), 1);
}

#[tokio::test]
async fn a_marker_exists_from_the_first_crate_until_the_tag() {
    let f = Fixture::ready().await;
    f.write("limit", "1");
    f.publish().await.unwrap_err();
    assert_eq!(f.state().marker.as_ref(), Some(&f.commit));
    // Also when only the draft is left to publish.
    std::fs::remove_file(f.dir.path().join("limit")).unwrap();
    f.state().refuse_publishing = true;
    f.publish().await.unwrap_err();
    assert_eq!(f.state().marker.as_ref(), Some(&f.commit));

    f.state().refuse_publishing = false;
    f.publish().await.unwrap();
    assert_eq!(f.state().marker, None);
    assert_eq!(f.state().marker_writes, ["POST", "DELETE"]);

    // One that a stopped run left behind goes away.
    f.state().marker = Some(f.commit.clone());
    let outcome = f.publish().await.unwrap();
    assert_eq!(outcome.status, Status::AlreadyPublished);
    assert_eq!(f.state().marker, None);
}

#[tokio::test]
async fn no_crate_goes_out_without_a_marker_for_this_commit() {
    let f = Fixture::ready().await;
    f.state().refuse_the_marker = true;
    let err = f.publish().await.unwrap_err().to_string();
    assert!(err.contains("could not create refs/communique"), "{err}");
    assert_eq!(f.uploads(), 0);

    f.state().refuse_the_marker = false;
    f.state().marker_writes.clear();
    f.state().marker = Some("c".repeat(40));
    f.refuses("made from cccccccccc").await;

    f.state().marker = None;
    f.state().replace_the_branch_meanwhile = true;
    let err = f.publish().await.unwrap_err().to_string();
    assert!(err.contains("is now at bbbbbbbbbb"), "{err}");
    assert_eq!(f.uploads(), 0);
    assert_eq!(f.state().marker, None);
}

#[tokio::test]
async fn a_release_without_crates_needs_no_marker() {
    let mut f = Fixture::ready().await;
    f.options.crates = None;
    // But one of another commit counts.
    f.state().marker = Some("c".repeat(40));
    f.refuses("made from cccccccccc").await;
    f.state().marker = None;
    f.publish().await.unwrap();
    assert!(f.state().marker_writes.is_empty());
}

#[tokio::test]
async fn a_dry_run_checks_and_changes_nothing() {
    let mut f = Fixture::ready().await;
    f.options.dry_run = true;
    let outcome = f.publish().await.unwrap();
    assert_eq!(outcome.status, Status::DryRun);
    assert_eq!(outcome.missing_crates.unwrap(), ["one", "two"]);
    assert!(f.state().writes.is_empty());
    assert_eq!(f.uploads(), 0);
}

#[tokio::test]
async fn a_run_that_stopped_between_two_crates_goes_on_with_the_second() {
    let f = Fixture::ready().await;
    f.write("limit", "1");
    let err = f.publish().await.unwrap_err().to_string();
    assert!(err.starts_with("cargo publish failed"), "{err}");
    assert!(err.contains("Missing on crates.io: two 0.3.0"), "{err}");
    assert!(err.contains("Already public: one 1.1.0"), "{err}");
    assert!(err.contains("The GitHub release is still a draft"), "{err}");
    assert!(f.state().writes.is_empty(), "the release stays a draft");

    std::fs::remove_file(f.dir.path().join("limit")).unwrap();
    let outcome = f.publish().await.unwrap();
    assert_eq!(outcome.status, Status::Published);
    assert_eq!(outcome.missing_crates.unwrap(), ["two"]);
    let log = std::fs::read_to_string(f.dir.path().join("publish.log")).unwrap();
    assert!(!log.lines().nth(1).unwrap().contains("one"), "{log}");
}

#[tokio::test]
async fn a_run_that_stopped_after_the_crates_only_publishes_the_draft() {
    let f = Fixture::ready().await;
    f.state().refuse_publishing = true;
    let err = f.publish().await.unwrap_err().to_string();
    assert!(err.contains("rule violations"), "{err}");
    assert!(err.contains("is still a draft"), "{err}");
    assert!(err.contains("The crates are public"), "{err}");

    f.state().refuse_publishing = false;
    let outcome = f.publish().await.unwrap();
    assert_eq!(outcome.status, Status::Published);
    assert_eq!(f.uploads(), 1);
}

#[tokio::test]
async fn a_draft_that_changed_while_the_crates_went_out_stays_a_draft() {
    let f = Fixture::ready().await;
    f.state().replace_a_file_meanwhile = true;
    let err = f.publish().await.unwrap_err().to_string();
    assert!(err.contains("has the checksum sha256:0"), "{err}");
    assert!(err.contains("The crates are public. The GitHub release is still a draft"));
    assert!(f.state().writes.is_empty());
}

#[tokio::test]
async fn a_draft_that_was_renamed_while_the_crates_went_out_stays_a_draft() {
    let f = Fixture::ready().await;
    f.state().rename_meanwhile = true;
    let err = f.publish().await.unwrap_err().to_string();
    assert!(err.contains("is now called v9.9.9"), "{err}");
    assert!(f.state().writes.is_empty());
}

#[tokio::test]
async fn a_tag_that_appeared_while_the_crates_went_out_stops_the_release() {
    let f = Fixture::ready().await;
    f.state().tag_meanwhile = true;
    let err = f.publish().await.unwrap_err().to_string();
    assert!(err.contains("made the tag v1.1.0 at cccccccccc"), "{err}");
    assert!(f.state().writes.is_empty());
    assert_eq!(f.state().releases[0]["draft"], true);
}

#[tokio::test]
async fn a_draft_that_somebody_published_meanwhile_is_fine() {
    let f = Fixture::ready().await;
    f.state().publish_meanwhile = true;
    let outcome = f.publish().await.unwrap();
    assert_eq!(outcome.status, Status::Published);
    assert!(f.state().writes.is_empty());

    // But not on another commit.
    let f = Fixture::ready().await;
    f.state().publish_meanwhile = true;
    f.state().tag_meanwhile = true;
    let err = f.publish().await.unwrap_err().to_string();
    assert!(err.contains("points to cccccccccc"), "{err}");
}

#[tokio::test]
async fn an_answer_that_breaks_off_is_checked() {
    let f = Fixture::ready().await;
    f.state().cut_the_answer = true;
    assert_eq!(f.publish().await.unwrap().status, Status::Published);

    let f = Fixture::ready().await;
    f.state().refuse_everything = true;
    let err = f.publish().await.unwrap_err().to_string();
    assert!(
        err.contains("It is unknown whether the GitHub release"),
        "{err}"
    );
    assert!(!err.contains("still a draft"), "{err}");
}

#[tokio::test]
async fn missing_crates_of_a_public_release_are_not_blamed_on_the_release() {
    let f = Fixture::ready().await;
    f.publish().await.unwrap();
    std::fs::remove_file(f.dir.path().join("registry/two-0.3.0")).unwrap();
    f.write("limit", "0");
    let err = f.publish().await.unwrap_err().to_string();
    assert!(err.contains("Missing on crates.io: two 0.3.0"), "{err}");
    assert!(err.contains("The GitHub release is public"), "{err}");

    // Also if somebody published it while the crates went out.
    let f = Fixture::ready().await;
    f.write("limit", "1");
    f.state().publish_meanwhile = true;
    let err = f.publish().await.unwrap_err().to_string();
    assert!(err.contains("Missing on crates.io: two 0.3.0"), "{err}");
    assert!(err.contains("The GitHub release is public"), "{err}");
}

#[tokio::test]
async fn a_conflict_after_the_upload_names_the_crates_that_are_public() {
    let f = Fixture::ready().await;
    f.write("limit", "1");
    f.state().other_crate_meanwhile = true;
    let err = f.publish().await.unwrap_err().to_string();
    assert!(err.contains("cargo publish failed"), "{err}");
    assert!(err.contains("Already public: one 1.1.0."), "{err}");
    assert!(err.contains("two 0.3.0: crates.io has 000"), "{err}");
    assert!(!err.contains("Missing on crates.io"), "{err}");
}

#[tokio::test]
async fn a_failed_lookup_does_not_hide_what_happened() {
    let f = Fixture::ready().await;
    f.state().crates_io_breaks = true;
    let err = f.publish().await.unwrap_err().to_string();
    assert!(err.contains("cargo publish succeeded"), "{err}");
    assert!(err.contains("unknown which of the crates"), "{err}");
    assert!(err.contains("crates.io answered 403"), "{err}");
    assert!(!err.contains("The crates are public"), "{err}");

    let f = Fixture::ready().await;
    f.state().hide_the_tag = true;
    let err = f.publish().await.unwrap_err().to_string();
    assert!(err.contains("could not read tags/v1.1.0"), "{err}");
    assert!(
        err.contains("The crates are public. The GitHub release is public"),
        "{err}"
    );
}

#[tokio::test]
async fn a_draft_whose_answer_got_lost_is_found_and_not_made_twice() {
    let mut f = Fixture::new().await;
    f.options.notes_file = Some(f.write("notes.md", "Text"));
    f.state().lose_the_new_draft = true;
    let outcome = f.publish().await.unwrap();
    assert_eq!(outcome.status, Status::Published);
    let state = f.state();
    assert_eq!(state.writes, ["POST /releases", "PATCH /releases/100"]);
    assert_eq!(state.releases.len(), 1);
}

#[tokio::test]
async fn lost_answers_are_not_failures() {
    let f = Fixture::ready().await;
    f.write("fail-anyway", "");
    f.state().lose_the_answer = true;
    let outcome = f.publish().await.unwrap();
    assert_eq!(outcome.status, Status::Published);
}

#[tokio::test]
async fn refuses_a_crate_that_crates_io_has_with_other_content() {
    let f = Fixture::ready().await;
    f.write("registry/two-0.3.0", &"0".repeat(64));
    f.refuses("two 0.3.0: crates.io has 000").await;
}

#[tokio::test]
async fn an_outage_of_crates_io_does_not_look_like_an_unpublished_crate() {
    let f = Fixture::ready().await;
    f.state().crates_io_is_down = true;
    f.refuses("crates.io answered 403").await;
}

#[tokio::test]
async fn refuses_a_crate_that_packs_differently_or_is_unknown() {
    let f = Fixture::ready().await;
    f.write(
        "crates.txt",
        &format!("{}  one-1.1.0.crate\n", "0".repeat(64)),
    );
    f.refuses("one 1.1.0 packs to").await;
    f.write(
        "crates.txt",
        &format!("{}  one-9.9.9.crate\n", "0".repeat(64)),
    );
    f.refuses("one-9.9.9.crate isn't a crate of this commit")
        .await;
    f.write("crates.txt", "");
    f.refuses("is empty").await;
}

#[tokio::test]
async fn refuses_a_draft_that_is_not_exactly_the_expected_one() {
    let f = Fixture::ready().await;
    let good = f.state().releases[0].clone();
    let extra = json!({"id": 9, "name": "extra", "state": "uploaded", "digest": "sha256:0"});
    f.state().releases[0]["assets"]
        .as_array_mut()
        .unwrap()
        .push(extra);
    f.refuses("extra isn't expected").await;

    f.state().releases[0] = good.clone();
    f.state().releases[0]["assets"]
        .as_array_mut()
        .unwrap()
        .remove(0);
    f.refuses("tool.tar.gz is missing").await;

    f.state().releases[0] = good.clone();
    f.state().releases[0]["assets"][0]["state"] = json!("starter");
    f.refuses("not uploaded completely").await;

    f.state().releases[0] = good.clone();
    f.state().releases[0]["assets"][0]["digest"] = json!("sha256:0");
    f.refuses("has the checksum sha256:0").await;

    f.state().releases[0] = good.clone();
    f.state().releases[0]["target_commitish"] = json!("main");
    f.refuses("is for main").await;

    f.state().releases[0] = good.clone();
    f.state().releases.push(good);
    f.refuses("there are 2 drafts").await;

    f.state().releases.clear();
    f.refuses("there is no draft").await;
}

#[test]
fn names_the_files_that_no_packslip_signs() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("files.txt");
    let sum = "a".repeat(64);
    let list = ["tool.tar.gz", "tool@1.1.0.zip", "packslip.sigstore.json"];
    let list: String = list.iter().map(|n| format!("{sum}  {n}\n")).collect();
    std::fs::write(&path, list).unwrap();
    let files = files::FileList::read(&path).unwrap();
    let unsigned = |signed: &[&str]| {
        let signed: Vec<_> = signed.iter().map(|s| s.to_string()).collect();
        super::draft::unsigned(&files, &signed).join(" ")
    };
    assert_eq!(unsigned(&["tool.tar.gz"]), "tool@1.1.0.zip");
    assert_eq!(unsigned(&["tool.tar.gz", "tool@1.1.0.zip"]), "");
}

#[tokio::test]
async fn a_draft_without_notes_needs_them() {
    let mut f = Fixture::ready().await;
    f.state().releases[0]["body"] = json!("Not published yet");
    f.refuses("has no release notes yet").await;
    f.options.notes_file = Some(f.write("notes.md", "Text"));
    f.publish().await.unwrap();
    assert_eq!(f.state().releases[0]["body"], "Text");
}

#[tokio::test]
async fn refuses_a_wrong_packslip() {
    let mut f = Fixture::ready().await;
    f.options.signer = Some(".github/workflows/other.yml@refs/heads/main".into());
    f.refuses("identity mismatch").await;
    f.options.signer = Some("release.yml".into());
    f.refuses("the signer has to look like").await;

    let f = Fixture::new().await;
    let packslip = f.packslip_for(&"a".repeat(40), b"archive");
    f.with_draft(packslip).refuses("is for the commit").await;

    let f = Fixture::new().await;
    let packslip = f.packslip_for(&f.commit, b"another archive");
    f.with_draft(packslip)
        .refuses("no such file with that checksum")
        .await;
}

#[tokio::test]
async fn refuses_when_the_branch_or_the_tag_is_somewhere_else() {
    let mut f = Fixture::ready().await;
    let commit = f.commit.clone();
    f.state().branch = Some("b".repeat(40));
    f.refuses("release/1.1.0 is now at bbbbbbbbbb").await;
    f.state().branch = None;
    f.refuses("doesn't exist").await;

    f.state().branch = Some(commit.clone());
    f.state().tags.insert("v1.1.0".into(), "c".repeat(40));
    f.refuses("points to cccccccccc").await;
    f.state().tags.insert("v1.1.0".into(), commit);
    f.refuses("there is no public release for it").await;

    f.options.commit = "abc".into();
    f.refuses("full commit hash").await;
}

#[tokio::test]
async fn packs_only_the_commit_that_is_published() {
    let f = Fixture::ready().await;
    let work = f.dir.path().join("work");
    git(&work, &["commit", "-q", "--allow-empty", "-m", "x"]);
    f.refuses("is checked out").await;
}

#[tokio::test]
async fn a_library_without_files_needs_no_draft() {
    let mut f = Fixture::new().await;
    f.refuses("the release notes are needed").await;
    f.options.release = "1.1.0".into();
    f.options.title = Some("Title".into());
    f.options.notes_file = Some(f.write("notes.md", "Text"));

    // The draft is made first and used again by the next run.
    f.write("limit", "0");
    f.publish().await.unwrap_err();
    assert_eq!(f.state().writes, ["POST /releases"]);
    std::fs::remove_file(f.dir.path().join("limit")).unwrap();
    let outcome = f.publish().await.unwrap();
    assert_eq!(outcome.status, Status::Published);
    let state = f.state();
    assert_eq!(state.writes, ["POST /releases", "PATCH /releases/100"]);
    assert_eq!(state.releases[0]["name"], "Title");
    assert_eq!(state.releases[0]["body"], "Text");
}

#[test]
fn only_versions_with_a_suffix_are_prereleases() {
    let config = ReleaseConfig::default();
    let commit = "a".repeat(40);
    for (name, expected) in [
        ("release/1.2.0-beta.1", true),
        ("v1.2.0", false),
        ("1.2.0+build-1", false),
    ] {
        let target = Target::new(&config, name, &commit).unwrap();
        assert_eq!(target.is_prerelease(), expected, "{name}");
    }
    assert!(Target::new(&config, "main", &commit).is_err());
}
