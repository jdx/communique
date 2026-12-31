//! Most tests use stand-ins for Apple's tools and run everywhere. The ones in
//! `on_a_mac` use the real tools with a self-made certificate. Only `notarytool`
//! is never real.

use std::os::unix::fs::PermissionsExt;
use std::process::Command;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use tar::{Builder, EntryType, Header};

use super::apple::{CERTIFICATE, CERTIFICATE_PASSWORD, NOTARY_ISSUER, NOTARY_KEY, NOTARY_KEY_ID};
use super::*;

const PASSWORD: &str = r#"a b"c\d$e'f#é"#;
const NOTARY_SECRET: &str = "-----BEGIN PRIVATE KEY-----\nnotary-secret\n-----END PRIVATE KEY-----";
const MACHO: &[u8] = b"\xcf\xfa\xed\xfeprogram";

const STAND_IN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src/release/sign/stand-in.sh");

/// Writes its arguments to a log. A signature is a line at the end of the file.
const CODESIGN: &str = r#"
printf 'codesign %s\n' "$*" >>"$LOG"
env | grep -q '^APPLE_' && exit 99
for file; do :; done
case "$*" in
*--sign*)
  if [ -f "$DIR/fail-sign" ]; then echo "$file: cannot sign" >&2; exit 1; fi
  if [ -f "$DIR/no-timestamp" ]; then rm "$DIR/no-timestamp"; echo "The timestamp service is not available." >&2; exit 1; fi
  while [ "$1" != --identifier ]; do shift; done
  printf '\nsigned:%s' "$2" >>"$file" ;;
*--verify*) grep -q '^signed:' "$file" || { echo "$file: not signed" >&2; exit 1; } ;;
*--entitlements*) cat "$DIR/signed-entitlements" ;;
*--display*)
  echo "Identifier=$(sed -n 's/^signed://p' "$file" | tail -1)" >&2
  echo "CodeDirectory v=20500 size=1 flags=$(cat "$DIR/flags") hashes=1" >&2
  echo "CDHash=abc123" >&2
  echo "Timestamp=Dec 30, 2026" >&2 ;;
esac
"#;

const SECURITY: &str = r#"
printf 'security %s\n' "$*" >>"$LOG"
case "$1" in
-i)
  read -r line
  printf '%s\n' "$line" >>"$DIR/stdin"
  case "$line" in
  create-keychain*) path=${line##* \"}; echo keychain >"${path%\"}" ;;
  import*) if [ -f "$DIR/fail-import" ]; then printf 'wrong password in: %s\n' "$line" >&2; exit 1; fi ;;
  esac ;;
list-keychains) [ $# -gt 3 ] || echo '    "/login.keychain-db"' ;;
find-identity)
  echo '  1) AAAA "Developer ID Application: Test (TEAM)" (CSSMERR_TP_NOT_TRUSTED)'
  echo '  1) AAAA "Developer ID Application: Test (TEAM)"' ;;
delete-keychain) rm "$2" ;;
esac
"#;

const XCRUN: &str = r#"
printf 'xcrun %s\n' "$*" >>"$LOG"
case "$2" in
submit)
  cp "$3" "$DIR/submitted.zip"
  [ "$4" = --key ] && cp "$5" "$DIR/submitted-key"
  cat "$DIR/answer"
  exit "$(cat "$DIR/submit-exit")" ;;
log) echo 'The binary is not signed' ;;
esac
"#;

struct Fixture {
    dir: tempfile::TempDir,
    tools: Tools,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        let fixture = Self {
            tools: Tools {
                dir: bin,
                pause: std::time::Duration::ZERO,
                deletion_timeout: std::time::Duration::from_secs(10),
            },
            dir,
        };
        fixture.tool("codesign", CODESIGN);
        fixture.tool("security", SECURITY);
        fixture.tool("plutil", "cat");
        fixture.tool("ditto", r#"cd "$5" && find . -type f | sort >"$6""#);
        fixture.fake_notarytool("Accepted", 0);
        fixture.set("flags", "0x10000(runtime)");
        fixture
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn set(&self, name: &str, text: &str) {
        std::fs::write(self.path(name), text).unwrap();
    }

    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.path(name)).unwrap_or_default()
    }

    /// The script isn't started itself, for the reason in `stand-in.sh`.
    fn tool(&self, name: &str, script: &str) {
        let dir = self.dir.path().display();
        std::fs::write(
            self.tools.dir.join(format!("{name}.script")),
            format!("DIR='{dir}'\nLOG='{dir}/log'\nexport LC_ALL=C\n{script}"),
        )
        .unwrap();
        let link = self.tools.dir.join(name);
        if !link.exists() {
            std::os::unix::fs::symlink(STAND_IN, link).unwrap();
        }
    }

    fn fake_notarytool(&self, status: &str, exit: i32) {
        self.tool("xcrun", XCRUN);
        self.set("answer", &format!(r#"{{"id":"1234","status":"{status}"}}"#));
        self.set("submit-exit", &exit.to_string());
    }

    fn archive(&self, name: &str, files: &[(&str, &[u8])]) -> PathBuf {
        let path = self.path(name);
        std::fs::write(&path, gzip(&tar(files))).unwrap();
        path
    }

    fn options(&self, archives: &[&PathBuf]) -> SignOptions {
        SignOptions {
            archives: archives.iter().map(|path| path.to_path_buf()).collect(),
            bins: vec!["tool".into()],
            identity: "Developer ID Application: Test (TEAM)".into(),
            identifier: "com.example.{{ bin_name }}".into(),
            entitlements: None,
            notarize: true,
            timeout: "30m".into(),
        }
    }

    async fn sign(&self, options: &SignOptions) -> std::result::Result<Signed, String> {
        sign_with(options, &keys(), &self.tools)
            .await
            .map_err(|err| err.to_string())
    }

    /// The keychain is gone, and no half-finished archive is left.
    fn assert_clean(&self) {
        let left: Vec<_> = std::fs::read_dir(self.dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.starts_with(".communique"))
            .collect();
        assert_eq!(left, Vec::<String>::new());
        let log = self.read("log");
        let keychain = log
            .lines()
            .find_map(|line| line.strip_prefix("security delete-keychain "))
            .expect("the keychain is deleted");
        assert!(!Path::new(keychain).parent().unwrap().exists());
    }
}

fn env(name: &str) -> Option<String> {
    Some(match name {
        CERTIFICATE => STANDARD.encode("certificate-secret"),
        CERTIFICATE_PASSWORD => PASSWORD.into(),
        NOTARY_KEY => STANDARD.encode(NOTARY_SECRET),
        NOTARY_KEY_ID => "KEYID".into(),
        NOTARY_ISSUER => "ISSUER".into(),
        _ => return None,
    })
}

fn keys() -> Keys {
    Keys::from_env(true, env).unwrap()
}

fn tar(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut builder = Builder::new(Vec::new());
    for (name, contents) in files {
        let mut header = Header::new_gnu();
        header.set_mode(0o755);
        header.set_uid(501);
        header.set_mtime(1_700_000_000);
        header.set_size(contents.len() as u64);
        builder.append_data(&mut header, name, *contents).unwrap();
    }
    let mut link = Header::new_gnu();
    link.set_entry_type(EntryType::Symlink);
    link.set_size(0);
    link.set_mode(0o777);
    builder.append_link(&mut link, "alias", "tool").unwrap();
    builder.into_inner().unwrap()
}

fn gzip(tar: &[u8]) -> Vec<u8> {
    let mut out = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    out.write_all(tar).unwrap();
    out.finish().unwrap()
}

fn contents(archive: &Path, name: &str) -> Vec<u8> {
    let archive = Archive::read(archive).unwrap();
    archive.contents(archive.find(name).unwrap()).to_vec()
}

#[tokio::test]
async fn signs_only_the_named_program_and_keeps_the_rest() {
    let f = Fixture::new();
    let long = format!("skills/{}/README.md", "long".repeat(40));
    let files: &[(&str, &[u8])] = &[
        ("LICENSE", b"license"),
        ("tool", MACHO),
        (&long, &[7; 1024]),
        ("other", MACHO),
    ];
    let archive = f.archive("tool.tar.gz", files);
    std::fs::set_permissions(&archive, std::fs::Permissions::from_mode(0o640)).unwrap();
    let before = Archive::read(&archive).unwrap();

    let signed = f.sign(&f.options(&[&archive])).await.unwrap();

    let expected = [MACHO, b"\nsigned:com.example.tool"].concat();
    assert_eq!(contents(&archive, "tool"), expected);
    let after = Archive::read(&archive).unwrap();
    before
        .check_changes(&after, &BTreeMap::from([(1, expected)]))
        .unwrap();
    assert_eq!(contents(&archive, "other"), MACHO);
    assert_eq!(contents(&archive, "README.md"), [7; 1024]);
    let mode = std::fs::metadata(&archive).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o640);

    // An ordinary tar can read it.
    let out = f.path("out");
    std::fs::create_dir(&out).unwrap();
    let tar = Command::new("tar")
        .arg("-xzf")
        .arg(&archive)
        .arg("-C")
        .arg(&out)
        .output()
        .unwrap();
    assert!(tar.status.success(), "{tar:?}");
    assert_eq!(std::fs::read(out.join("other")).unwrap(), MACHO);
    assert_eq!(
        std::fs::read_link(out.join("alias")).unwrap(),
        Path::new("tool")
    );

    assert_eq!(signed.submission.as_deref(), Some("1234"));
    let result = &signed.archives[0];
    assert_eq!(result.programs[0].path, "tool");
    assert_eq!(result.programs[0].identifier, "com.example.tool");
    assert_eq!(result.programs[0].cdhash, "abc123");
    let digest: String = Sha256::digest(std::fs::read(&archive).unwrap())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    assert_eq!(result.sha256, digest);
    f.assert_clean();
}

#[tokio::test]
async fn the_same_input_gives_the_same_archive() {
    let f = Fixture::new();
    let one = f.archive("one.tar.gz", &[("tool", MACHO), ("a", b"a")]);
    let two = f.archive("two.tar.gz", &[("tool", MACHO), ("a", b"a")]);
    f.sign(&f.options(&[&one])).await.unwrap();
    f.sign(&f.options(&[&two])).await.unwrap();
    assert_eq!(std::fs::read(one).unwrap(), std::fs::read(two).unwrap());
}

#[tokio::test]
async fn all_archives_go_to_apple_in_one_request() {
    let f = Fixture::new();
    let arm = f.archive("arm.tar.gz", &[("tool", MACHO)]);
    let intel = f.archive("intel.tgz", &[("intel/tool", MACHO)]);
    let signed = f.sign(&f.options(&[&arm, &intel])).await.unwrap();
    assert_eq!(signed.archives[1].programs[0].path, "intel/tool");
    assert_eq!(f.read("submitted.zip"), "./0/0/tool\n./1/0/tool\n");
    assert_eq!(f.read("log").matches("notarytool submit").count(), 1);
}

#[tokio::test]
async fn keys_are_never_arguments() {
    let f = Fixture::new();
    let archive = f.archive("tool.tar.gz", &[("tool", MACHO)]);
    f.sign(&f.options(&[&archive])).await.unwrap();

    let stdin = f.read("stdin");
    let password = stdin
        .lines()
        .find_map(|line| line.strip_prefix("create-keychain -p "))
        .and_then(|rest| rest.split(' ').next())
        .unwrap();
    assert_eq!(password.len(), 64);
    let log = f.read("log");
    for secret in [
        password,
        PASSWORD,
        &STANDARD.encode("certificate-secret"),
        "notary-secret",
    ] {
        assert!(!log.contains(secret), "{log}");
    }
    assert!(stdin.contains(r#"-P "a b\"c\\d$e'f#é" "#), "{stdin}");
    // Base64 and plain text are both fine for this one.
    assert_eq!(f.read("submitted-key"), NOTARY_SECRET);
    assert!(log.contains("--key-id KEYID --issuer ISSUER --output-format json --timeout 30m"));
    // The keychain is gone before the long wait.
    assert!(log.find("delete-keychain") < log.find("notarytool submit"));
}

#[tokio::test]
async fn a_failure_leaves_the_archive_and_no_keychain() {
    type Prepare = fn(&Fixture);
    let cases: [(Prepare, &str); 7] = [
        (|f| f.set("fail-sign", ""), "cannot sign"),
        (|f| f.set("fail-import", ""), "importing the certificate"),
        (
            |f| f.set("flags", "0x0(none)"),
            "without the hardened runtime",
        ),
        (|f| f.fake_notarytool("Invalid", 0), "Invalid"),
        (|f| f.fake_notarytool("Accepted", 1), "submission 1234"),
        (|f| f.fake_notarytool("In Progress", 1), "In Progress"),
        (
            |f| {
                f.set("answer", "");
                f.set("submit-exit", "1");
            },
            "sending the programs to Apple failed",
        ),
    ];
    for (prepare, message) in cases {
        let f = Fixture::new();
        let archive = f.archive("tool.tar.gz", &[("tool", MACHO)]);
        let before = std::fs::read(&archive).unwrap();
        prepare(&f);
        let err = f.sign(&f.options(&[&archive])).await.unwrap_err();
        assert!(err.contains(message), "{message}: {err}");
        assert!(!err.contains(PASSWORD), "{err}");
        assert!(!err.contains(r#"a b\"c"#), "{err}");
        assert_eq!(std::fs::read(&archive).unwrap(), before);
        f.assert_clean();
    }
}

#[tokio::test]
async fn changes_archives_back_if_a_later_one_cannot_be_replaced() {
    let f = Fixture::new();
    let one = f.archive("one.tar.gz", &[("tool", MACHO)]);
    let two = f.archive("two.tar.gz", &[("tool", MACHO)]);
    std::fs::set_permissions(&one, std::fs::Permissions::from_mode(0o640)).unwrap();
    let before = std::fs::read(&one).unwrap();
    // The last step before the archives are replaced.
    f.tool(
        "xcrun",
        r#"rm "$DIR/two.tar.gz"; mkdir "$DIR/two.tar.gz"; cat "$DIR/answer""#,
    );
    let err = f.sign(&f.options(&[&one, &two])).await.unwrap_err();
    assert!(
        err.contains("cannot replace") && err.contains("two.tar.gz"),
        "{err}"
    );
    assert_eq!(std::fs::read(&one).unwrap(), before);
    let mode = std::fs::metadata(&one).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o640);
    f.assert_clean();
}

#[tokio::test]
async fn refuses_a_program_that_another_entry_replaces() {
    let f = Fixture::new();
    // The path of the program, and of a link next to it.
    for (program, link, works) in [
        ("tool", "tool", false),
        ("tool", "./tool", false),
        ("bin/tool", "bin", false),
        ("bin/tool", "bin/tool2", true),
        ("bin/tool", "bi", true),
    ] {
        let mut builder = Builder::new(Vec::new());
        let mut header = Header::new_gnu();
        header.set_size(MACHO.len() as u64);
        builder.append_data(&mut header, program, MACHO).unwrap();
        let mut header = Header::new_gnu();
        header.set_entry_type(EntryType::Symlink);
        header.set_size(0);
        builder.append_link(&mut header, link, "other").unwrap();
        let archive = f.path("tool.tar.gz");
        std::fs::write(&archive, gzip(&builder.into_inner().unwrap())).unwrap();
        let result = f.sign(&f.options(&[&archive])).await;
        assert_eq!(result.is_ok(), works, "{program} {link}: {result:?}");
    }
}

#[test]
fn keeps_the_old_archive_if_it_cannot_be_changed_back() {
    let f = Fixture::new();
    let one = f.archive("one.tar.gz", &[("tool", MACHO)]);
    let before = std::fs::read(&one).unwrap();
    let two = f.path("missing");
    // Makes the first archive impossible to restore, just before the second fails.
    let files = [&one, &two].into_iter().map(|path| {
        if path == &two {
            std::fs::remove_file(&one).unwrap();
            std::fs::create_dir(&one).unwrap();
        }
        (path.as_path(), temporary_file_beside(&one).unwrap())
    });
    let err = replace_all(files).unwrap_err().to_string();
    let copy = err.split("The unsigned archive is in ").nth(1).unwrap();
    assert_eq!(std::fs::read(copy).unwrap(), before);
}

#[tokio::test]
async fn replaces_the_archive_behind_a_symlink() {
    let f = Fixture::new();
    let archive = f.archive("tool.tar.gz", &[("tool", MACHO)]);
    let link = f.path("link.tar.gz");
    std::os::unix::fs::symlink(&archive, &link).unwrap();
    let signed = f.sign(&f.options(&[&link])).await.unwrap();
    assert_eq!(signed.archives[0].path, link);
    assert_eq!(std::fs::read_link(&link).unwrap(), archive);
    assert_ne!(contents(&archive, "tool"), MACHO);
}

#[tokio::test]
async fn does_not_wait_forever_for_the_keychain() {
    let mut f = Fixture::new();
    let archive = f.archive("tool.tar.gz", &[("tool", MACHO)]);
    f.tool(
        "security",
        &format!("{SECURITY}\n").replace(r#"rm "$2""#, "exec sleep 60"),
    );
    f.tools.deletion_timeout = std::time::Duration::from_millis(200);
    let start = std::time::Instant::now();
    f.sign(&f.options(&[&archive])).await.unwrap();
    assert!(start.elapsed().as_secs() < 30);
    f.assert_clean();
}

#[tokio::test]
async fn shows_apples_log_for_a_rejection() {
    let f = Fixture::new();
    let archive = f.archive("tool.tar.gz", &[("tool", MACHO)]);
    f.fake_notarytool("Invalid", 0);
    let err = f.sign(&f.options(&[&archive])).await.unwrap_err();
    assert!(err.contains("The binary is not signed"), "{err}");
}

#[tokio::test]
async fn stopping_deletes_the_keychain() {
    let f = Fixture::new();
    let archive = f.archive("tool.tar.gz", &[("tool", MACHO)]);
    f.tool("codesign", "echo started >\"$DIR/started\"\nexec sleep 60");
    let options = f.options(&[&archive]);
    let stopped = async {
        while !f.path("started").exists() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    };
    tokio::select! {
        _ = f.sign(&options) => panic!("codesign should still run"),
        () = stopped => (),
    }
    f.assert_clean();
}

#[tokio::test]
async fn asks_again_for_a_timestamp() {
    let f = Fixture::new();
    let archive = f.archive("tool.tar.gz", &[("tool", MACHO)]);
    f.set("no-timestamp", "");
    f.sign(&f.options(&[&archive])).await.unwrap();
    assert_eq!(f.read("log").matches("--sign").count(), 2);
}

#[tokio::test]
async fn compares_the_entitlements() {
    let f = Fixture::new();
    let archive = f.archive("tool.tar.gz", &[("tool", MACHO)]);
    f.set("wanted.plist", "<plist>a</plist>");
    let mut options = f.options(&[&archive]);
    options.entitlements = Some(f.path("wanted.plist"));
    options.notarize = false;
    f.set("signed-entitlements", "<plist>b</plist>\0");
    let err = f.sign(&options).await.unwrap_err();
    assert!(err.contains("doesn't have the entitlements"), "{err}");

    f.set("signed-entitlements", "<plist>a</plist>\0");
    let signed = f.sign(&options).await.unwrap();
    assert_eq!(signed.submission, None);
    assert!(!f.read("log").contains("xcrun"));
}

#[tokio::test]
async fn refuses_archives_that_do_not_fit() {
    let f = Fixture::new();
    let good = f.archive("good.tar.gz", &[("tool", MACHO)]);
    type Files<'a> = &'a [(&'a str, &'a [u8])];
    let cases: [(Files, &str); 4] = [
        (&[("bin/other", MACHO)], "tool is missing"),
        (&[("tool", b"\x7fELF")], "not a macOS program"),
        (&[("tool", b"#!/bin/sh")], "not a macOS program"),
        (
            &[("tool", MACHO), ("completions/tool", b"x")],
            "more than once",
        ),
    ];
    for (files, message) in cases {
        let bad = f.archive("bad.tar.gz", files);
        let err = f.sign(&f.options(&[&good, &bad])).await.unwrap_err();
        assert!(
            err.contains(message) && err.contains("bad.tar.gz"),
            "{message}: {err}"
        );
    }
    // Apple's keys aren't touched for that.
    assert_eq!(f.read("log"), "");

    let twice = f.path("./good.tar.gz");
    let err = f.sign(&f.options(&[&good, &twice])).await.unwrap_err();
    assert!(err.contains("named twice"), "{err}");

    let both = f.archive(
        "both.tar.gz",
        &[("tool", MACHO), ("completions/tool", b"x")],
    );
    let mut options = f.options(&[&both]);
    options.bins = vec!["./tool".into()];
    f.sign(&options).await.unwrap();
    assert_eq!(contents(&both, "completions/tool"), b"x");
}

#[tokio::test]
async fn refuses_wrong_options() {
    let f = Fixture::new();
    let archive = f.archive("tool.tar.gz", &[("tool", MACHO), ("two", MACHO)]);
    type Change = fn(&mut SignOptions);
    let cases: [(Change, &str); 8] = [
        (|o| o.archives.clear(), "at least one archive"),
        (|o| o.bins.clear(), "at least one program"),
        (|o| o.identity.clear(), "certificate is empty"),
        (
            |o| o.identity = "Test".into(),
            "It has: \"Developer ID Application: Test (TEAM)\" (AAAA)",
        ),
        (
            |o| o.identifier = "com.example.{{ name }}".into(),
            "identifier",
        ),
        (|o| o.timeout = "30 minutes".into(), "timeout"),
        (|o| o.archives = vec!["tool.zip".into()], ".tar.gz"),
        (
            |o| {
                o.bins.push("two".into());
                o.identifier = "com.example".into();
            },
            "both be called",
        ),
    ];
    for (change, message) in cases {
        let mut options = f.options(&[&archive]);
        change(&mut options);
        let err = f.sign(&options).await.unwrap_err();
        assert!(err.contains(message), "{message}: {err}");
    }
}

#[tokio::test]
async fn keeps_attributes_and_refuses_what_it_cannot_change() {
    let f = Fixture::new();
    let with = |key: &str, value: &[u8]| {
        let mut builder = Builder::new(Vec::new());
        builder.append_pax_extensions([(key, value)]).unwrap();
        let mut header = Header::new_gnu();
        header.set_size(MACHO.len() as u64);
        builder.append_data(&mut header, "tool", MACHO).unwrap();
        builder.into_inner().unwrap()
    };
    let archive = f.path("tool.tar.gz");
    std::fs::write(&archive, gzip(&with("mtime", b"1700000000.5"))).unwrap();
    let before = Archive::read(&archive).unwrap();
    f.sign(&f.options(&[&archive])).await.unwrap();
    let after = Archive::read(&archive).unwrap();
    let changes = BTreeMap::from([(0, after.contents(0).to_vec())]);
    assert_ne!(before.contents(0), after.contents(0));
    before.check_changes(&after, &changes).unwrap();

    let size = MACHO.len().to_string();
    std::fs::write(&archive, gzip(&with("size", size.as_bytes()))).unwrap();
    let err = f.sign(&f.options(&[&archive])).await.unwrap_err();
    assert!(err.contains("cannot be changed"), "{err}");

    // The same for all files that follow, in front of the program and behind it.
    for (key, works) in [("size", false), ("path", false), ("comment", true)] {
        let mut tar = with(key, size.as_bytes());
        tar[156] = b'g';
        tar[148..156].fill(b' ');
        let sum: u32 = tar[..512].iter().map(|byte| u32::from(*byte)).sum();
        tar[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        let mut behind = tar.clone();
        let end = behind.len() - 1024;
        behind[..end].rotate_left(1024);
        for tar in [tar, behind] {
            std::fs::write(&archive, gzip(&tar)).unwrap();
            let result = f.sign(&f.options(&[&archive])).await;
            assert_eq!(result.is_ok(), works, "{key}: {result:?}");
            if let Err(err) = result {
                assert!(err.contains("cannot be changed"), "{key}: {err}");
            }
        }
    }

    let tar = tar(&[("tool", &[1; 2048])]);
    std::fs::write(&archive, gzip(&tar[..1024])).unwrap();
    assert!(f.sign(&f.options(&[&archive])).await.is_err());
}

#[test]
fn names_all_missing_keys() {
    let missing = |notarize, env: fn(&str) -> Option<String>| {
        Keys::from_env(notarize, env).err().unwrap().to_string()
    };
    assert!(missing(true, |_| Some("\n".into())).contains(
        "APPLE_CERTIFICATE, APPLE_CERTIFICATE_PASSWORD, APPLE_NOTARY_KEY, \
             APPLE_NOTARY_KEY_ID, APPLE_NOTARY_ISSUER"
    ));
    assert!(!missing(false, |_| None).contains("NOTARY"));
    // The message doesn't repeat what was in the variable.
    let err = missing(false, |_| Some("se?cret".into()));
    assert!(
        err.contains("not valid base64") && !err.contains("se?cret"),
        "{err}"
    );
}

#[test]
fn chooses_the_certificate() {
    let listed = r#"
Policy: Code Signing
  Matching identities
  1) AAAA "Developer ID Application: Ann (ONE)"
  2) BBBB "Developer ID Application: Ann (ONE)"
  3) CCCC "Developer ID Application: Old (TWO)" (CSSMERR_TP_CERT_EXPIRED)
     3 identities found
"#;
    let err = |wanted| {
        apple::choose_identity(listed, wanted)
            .unwrap_err()
            .to_string()
    };
    assert!(err("Developer ID Application: Ann (ONE)").contains("more than one"));
    assert!(err("Developer ID Application: Old (TWO)").contains("EXPIRED"));
    assert!(err("Ann").contains("no certificate"));
    let chosen = apple::choose_identity(listed, "bb:bb").unwrap();
    assert_eq!(chosen.fingerprint, "BBBB");
}

#[test]
fn notices_other_changes() {
    let f = Fixture::new();
    let files: &[(&str, &[u8])] = &[("tool", MACHO), ("a", b"a")];
    let old = Archive::read(&f.archive("old.tar.gz", files)).unwrap();
    let changes = BTreeMap::from([(0, b"new".to_vec())]);
    for other in [
        [("tool", &b"new"[..]), ("a", b"b")],
        [("tool", b"else"), ("a", b"a")],
        [("tool", b"new"), ("b", b"a")],
    ] {
        let new = Archive::read(&f.archive("new.tar.gz", &other)).unwrap();
        assert!(old.check_changes(&new, &changes).is_err());
    }
    let new = Archive::read(&f.archive("new.tar.gz", &[("tool", b"new"), ("a", b"a")])).unwrap();
    old.check_changes(&new, &changes).unwrap();
}

#[test]
fn knows_macos_programs() {
    assert!(is_macho(b"\xcf\xfa\xed\xfe"));
    assert!(is_macho(b"\xca\xfe\xba\xbe\0\0\0\x02"));
    assert!(!is_macho(b"\xca\xfe\xba\xbe\0\0\0\x41"));
    assert!(!is_macho(b""));
}

#[cfg(target_os = "macos")]
mod on_a_mac {
    use super::*;

    fn run(command: &mut Command) -> String {
        let output = command.output().unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.status.success(), "{command:?}: {text}");
        text
    }

    /// Real tools except for `xcrun`, and a real program in an archive.
    fn fixture() -> (Fixture, PathBuf, String) {
        let f = Fixture::new();
        for tool in ["codesign", "security", "ditto", "plutil"] {
            let path = f.tools.dir.join(tool);
            std::fs::remove_file(&path).unwrap();
            std::os::unix::fs::symlink(format!("/usr/bin/{tool}"), path).unwrap();
        }
        f.set(
            "openssl.cnf",
            "[req]\ndistinguished_name=dn\n[dn]\n[leaf]\nbasicConstraints=critical,CA:FALSE\n\
             keyUsage=critical,digitalSignature\nextendedKeyUsage=critical,codeSigning\n",
        );
        run(Command::new("/usr/bin/openssl")
            .current_dir(f.dir.path())
            .args([
                "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "2",
            ])
            .args(["-keyout", "key.pem", "-out", "cert.pem"])
            .args(["-subj", "/CN=communique test", "-config", "openssl.cnf"])
            .args(["-extensions", "leaf"]));
        run(Command::new("/usr/bin/openssl")
            .current_dir(f.dir.path())
            .args(["pkcs12", "-export", "-inkey", "key.pem", "-in", "cert.pem"])
            .args(["-out", "cert.p12", "-passout", "env:PASSWORD"])
            .env("PASSWORD", PASSWORD));
        let certificate = STANDARD.encode(std::fs::read(f.path("cert.p12")).unwrap());

        f.set("main.c", "int main(void) { return 0; }");
        let package = f.path("package");
        std::fs::create_dir_all(package.join("docs")).unwrap();
        std::fs::write(package.join("docs/README.md"), "read me").unwrap();
        run(Command::new("cc")
            .env("TMPDIR", f.dir.path())
            .current_dir(f.dir.path())
            .args(["-arch", "arm64", "-arch", "x86_64", "main.c", "-o"])
            .arg(package.join("tool")));
        // Apple's tar also stores attributes, which must survive.
        run(Command::new("xattr")
            .args(["-w", "com.example.note", "kept"])
            .arg(package.join("docs/README.md")));
        let archive = f.path("tool.tar.gz");
        run(Command::new("/usr/bin/tar")
            .arg("-czf")
            .arg(&archive)
            .arg("-C")
            .arg(&package)
            .args(["tool", "docs"]));
        (f, archive, certificate)
    }

    fn keys(certificate: String, password: &'static str) -> Keys {
        Keys::from_env(true, |name| match name {
            CERTIFICATE => Some(certificate.clone()),
            CERTIFICATE_PASSWORD => Some(password.into()),
            name => env(name),
        })
        .unwrap()
    }

    fn keychains() -> String {
        run(Command::new("/usr/bin/security").arg("list-keychains"))
    }

    // One test, because the list of keychains belongs to the whole computer.
    #[tokio::test]
    async fn signs_with_apples_tools() {
        let (f, archive, certificate) = fixture();
        f.set(
            "entitlements.plist",
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>com.apple.security.cs.disable-library-validation</key><false/>
  <key>com.apple.security.cs.allow-dyld-environment-variables</key><true/>
</dict></plist>"#,
        );
        let mut options = f.options(&[&archive]);
        options.identity = "communique test".into();
        options.entitlements = Some(f.path("entitlements.plist"));
        let before = std::fs::read(&archive).unwrap();
        let list = keychains();

        // Failures first: they must leave everything as it was.
        let wrong = sign_with(&options, &keys(certificate.clone(), "wrong"), &f.tools).await;
        let err = wrong.unwrap_err().to_string();
        assert!(err.contains("importing the certificate"), "{err}");
        assert_eq!(std::fs::read(&archive).unwrap(), before);
        assert_eq!(keychains(), list);

        let good = keys(certificate, PASSWORD);
        f.fake_notarytool("Invalid", 0);
        let err = sign_with(&options, &good, &f.tools).await.unwrap_err();
        assert!(err.to_string().contains("Invalid"), "{err}");
        assert_eq!(std::fs::read(&archive).unwrap(), before);
        assert_eq!(keychains(), list);

        f.fake_notarytool("Accepted", 0);
        let signed = sign_with(&options, &good, &f.tools).await.unwrap();
        assert_eq!(keychains(), list);
        assert_eq!(signed.archives[0].programs[0].cdhash.len(), 40);

        let out = f.path("out");
        std::fs::create_dir(&out).unwrap();
        run(Command::new("/usr/bin/tar")
            .arg("-xzf")
            .arg(&archive)
            .arg("-C")
            .arg(&out));
        run(&mut Command::new(out.join("tool")));
        run(Command::new("/usr/bin/codesign")
            .args(["--verify", "--strict", "--all-architectures"])
            .arg(out.join("tool")));
        let note = run(Command::new("xattr")
            .args(["-p", "com.example.note"])
            .arg(out.join("docs/README.md")));
        assert_eq!(note.trim(), "kept");
        for arch in ["arm64", "x86_64"] {
            let details = run(Command::new("/usr/bin/codesign")
                .args(["--display", "--verbose=4", "--architecture", arch])
                .arg(out.join("tool")));
            for part in [
                "Identifier=com.example.tool\n",
                "(runtime)",
                "Timestamp=",
                "Authority=communique test\n",
            ] {
                assert!(details.contains(part), "{arch} {part}: {details}");
            }
        }
        // The zip for Apple holds the program under its own name.
        let zip = run(Command::new("/usr/bin/unzip")
            .arg("-l")
            .arg(f.path("submitted.zip")));
        assert!(zip.contains("0/0/tool"), "{zip}");
    }
}
