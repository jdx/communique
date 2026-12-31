use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::*;
use crate::test_helpers::TempRepo;

const CRATES_IO: &str = "registry+https://github.com/rust-lang/crates.io-index";

/// An archive with entries whose names nothing checks.
fn archive(entries: &[(&str, tar::EntryType, &[u8])]) -> Vec<u8> {
    let gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let mut builder = tar::Builder::new(gzip);
    for (name, kind, content) in entries {
        let mut header = tar::Header::new_gnu();
        header.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
        header.set_entry_type(*kind);
        header.set_size(content.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        builder.append(&header, *content).unwrap();
    }
    builder.into_inner().unwrap().finish().unwrap()
}

fn sum(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn package(name: &str, version: &str, archive: &[u8]) -> Package {
    Package {
        name: name.into(),
        version: version.into(),
        checksum: sum(archive),
    }
}

fn lock(packages: &[(&Package, &str)]) -> String {
    let mut text = "version = 4\n\n[[package]]\nname = \"own\"\nversion = \"1.0.0\"\n".to_string();
    for (package, source) in packages {
        text.push_str(&format!(
            "\n[[package]]\nname = \"{}\"\nversion = \"{}\"\nsource = \"{source}\"\nchecksum = \"{}\"\n",
            package.name, package.version, package.checksum
        ));
    }
    text
}

async fn serve(server: &MockServer, package: &Package, archive: Vec<u8>) {
    let (name, version) = (&package.name, &package.version);
    Mock::given(method("GET"))
        .and(path(format!("/{name}/{name}-{version}.crate")))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(archive))
        .mount(server)
        .await;
}

/// What a review finds between two lock files.
async fn review(server: &MockServer, old: &str, new: &str) -> Material {
    review_unvetted(server, old, new, None).await
}

async fn review_unvetted(
    server: &MockServer,
    old: &str,
    new: &str,
    unvetted: Option<&BTreeSet<Package>>,
) -> Material {
    let temp = TempRepo::new();
    temp.write_file("Cargo.lock", old);
    temp.commit("one");
    temp.tag("one");
    temp.write_file("Cargo.lock", new);
    temp.write_file("tool/Cargo.lock", new);
    temp.commit("two");
    let repo = Repo::new(temp.path());
    let (one, two) = (repo.commit("one").unwrap(), repo.commit("HEAD").unwrap());
    let mut material = Material::default();
    add(
        &mut material,
        &repo,
        Some(&one),
        &two,
        unvetted,
        &server.uri(),
    )
    .await
    .unwrap();
    material
}

use tar::EntryType::{Regular, Symlink};

#[tokio::test]
async fn an_update_is_compared_and_a_new_crate_read_completely() {
    let server = MockServer::start().await;
    let old = archive(&[
        ("a-1.2.0/src/lib.rs", Regular, b"one\n"),
        ("a-1.2.0/src/same.rs", Regular, b"same\n"),
        ("a-1.2.0/Cargo.toml", Regular, b"\n"),
        ("a-1.2.0/build.rs", Regular, b"check()\n"),
    ]);
    let new = archive(&[
        ("a-1.10.0/src/lib.rs", Regular, b"one\nsteal()\n"),
        ("a-1.10.0/src/same.rs", Regular, b"same\n"),
        ("a-1.10.0/Cargo.toml", Regular, b"\n"),
        ("a-1.10.0/tests/data.rs", Regular, b"run()\n"),
    ]);
    let other = archive(&[("b-0.1.0/build.rs", Regular, b"fn main() {}\n")]);
    let (a1, a2) = (package("a", "1.2.0", &old), package("a", "1.10.0", &new));
    let b = package("b", "0.1.0", &other);
    serve(&server, &a1, old).await;
    serve(&server, &a2, new).await;
    serve(&server, &b, other).await;

    let found = review(
        &server,
        &lock(&[(&a1, CRATES_IO)]),
        &lock(&[(&a2, CRATES_IO), (&b, CRATES_IO)]),
    )
    .await;

    let items: Vec<_> = found
        .items
        .iter()
        .map(|item| (&*item.name, &*item.note, &*item.text))
        .collect();
    assert_eq!(
        items,
        [
            (
                "crate b 0.1.0: build.rs",
                "a new dependency",
                "   1 +fn main() {}\n"
            ),
            (
                "crate a 1.10.0: src/lib.rs",
                "changes since 1.2.0",
                "   1  one\n   2 +steal()\n"
            ),
            (
                "crate a 1.10.0: tests/data.rs",
                "changes since 1.2.0",
                "   1 +run()\n"
            ),
            (
                "crate a 1.10.0: build.rs",
                "changes since 1.2.0, deleted",
                "     -check()\n"
            ),
        ]
    );
    assert_eq!(found.packages[1].package, a2);
    assert_eq!(found.packages[1].items, 1..4);
    assert!(found.packages.iter().all(|reading| !reading.incomplete));
    assert!(found.unread.is_empty() && found.findings.is_empty());
    assert_eq!(found.dependencies, 2);
}

#[tokio::test]
async fn a_wrong_checksum_is_a_finding() {
    let server = MockServer::start().await;
    let real = archive(&[("a-1.0.0/lib.rs", Regular, b"real\n")]);
    let a = package("a", "1.0.0", &real);
    serve(
        &server,
        &a,
        archive(&[("a-1.0.0/lib.rs", Regular, b"other\n")]),
    )
    .await;
    let found = review(&server, &lock(&[]), &lock(&[(&a, CRATES_IO)])).await;
    assert_eq!(found.unread, ["crate a 1.0.0 (wrong checksum)"]);
    assert_eq!(found.findings[0].severity, Severity::High);
    assert!(found.items.is_empty() && found.packages.is_empty());
}

#[tokio::test]
async fn another_checksum_for_the_same_version_is_a_finding() {
    let server = MockServer::start().await;
    let new = archive(&[("a-1.0.0/lib.rs", Regular, b"new\n")]);
    let a = package("a", "1.0.0", &new);
    let before = package("a", "1.0.0", b"something else");
    serve(&server, &a, new).await;
    let found = review(
        &server,
        &lock(&[(&before, CRATES_IO)]),
        &lock(&[(&a, CRATES_IO)]),
    )
    .await;
    assert!(found.findings[0].text.contains("another one than before"));
    // The old one can't be downloaded, so all of the new one is read.
    assert_eq!(found.items[0].text, "   1 +new\n");
}

#[tokio::test]
async fn what_cannot_be_read_is_named() {
    let server = MockServer::start().await;
    let missing = package("missing", "1.0.0", b"");
    let git = package("git", "1.0.0", b"");
    let odd = archive(&[
        ("odd-1.0.0/lib.rs", Regular, b"x\n"),
        ("odd-1.0.0/LIB.rs", Regular, b"y\n"),
        ("odd-1.0.0/logo.png", Regular, b"\0\0"),
        ("odd-1.0.0/link", Symlink, b""),
        ("../outside", Regular, b"z\n"),
        ("other-1.0.0/lib.rs", Regular, b"z\n"),
    ]);
    let broken = b"not an archive".to_vec();
    let (o, b) = (
        package("odd", "1.0.0", &odd),
        package("broken", "1.0.0", &broken),
    );
    Mock::given(path("/missing/missing-1.0.0.crate"))
        .respond_with(ResponseTemplate::new(403))
        .mount(&server)
        .await;
    serve(&server, &o, odd).await;
    serve(&server, &b, broken).await;
    let new = lock(&[
        (&missing, CRATES_IO),
        (&git, "git+https://example.com/git"),
        (&o, CRATES_IO),
        (&b, CRATES_IO),
    ]);
    let mut found = review(&server, "not a lock file", &new).await;
    found.unread.sort();
    assert_eq!(
        found.unread,
        [
            "crate broken 1.0.0 (a broken or too large archive)",
            "crate git 1.0.0 (from git+https://example.com/git, not from crates.io with a checksum)",
            "crate missing 1.0.0 (not on crates.io)",
            "crate odd 1.0.0: ../outside (an unusual path)",
            "crate odd 1.0.0: LIB.rs (twice in the archive)",
            "crate odd 1.0.0: link (not an ordinary file)",
            "crate odd 1.0.0: logo.png (not text)",
            "crate odd 1.0.0: other-1.0.0/lib.rs (outside the folder of the crate)",
            "the earlier packages in Cargo.lock (a link, too large, or not a valid lock file)",
        ]
    );
    assert!(found.packages[0].incomplete);
    assert_eq!(found.dependencies, 4);
}

#[tokio::test]
async fn large_crates_are_named_and_not_read() {
    let server = MockServer::start().await;
    let text = "x\n".repeat(MAX_TEXT / 4);
    let large = archive(&[("large-1.0.0/lib.rs", Regular, text.as_bytes())]);
    let l = package("large", "1.0.0", &large);
    serve(&server, &l, large).await;
    let found = review(&server, &lock(&[]), &lock(&[(&l, CRATES_IO)])).await;
    assert!(found.unread[0].contains("too large"), "{:?}", found.unread);
    assert!(found.items.is_empty() && found.packages[0].incomplete);
}

#[test]
fn files_that_take_much_memory_are_not_read() {
    let files = |files: Vec<(String, Vec<u8>)>| Files {
        files: files.into_iter().collect(),
        odd: Vec::new(),
        version: "1.0.0".into(),
    };
    let huge = vec![b'\n'; MAX_FILE as usize + 1];
    let huge = || files(vec![("huge".into(), huge.clone())]);
    let found = compare("a", huge(), None).unwrap();
    assert_eq!(found.unread, ["a: huge (too large: 10.0 MB)"]);
    let deleted = compare("a", files(Vec::new()), Some(huge())).unwrap();
    assert_eq!(deleted.unread, found.unread);

    let empty = (0..MAX_TEXT / 100).map(|n| (format!("{n}"), Vec::new()));
    let found = compare("a", files(empty.collect()), None).unwrap();
    assert!(found.items.is_empty() && found.unread.len() == 1);
    assert!(found.unread[0].starts_with("a (too large"));

    let hidden = |n| (format!("{n}"), "a\u{202E}".into());
    let found = compare("a", files((0..200).map(hidden).collect()), None).unwrap();
    assert_eq!((found.items.len(), found.findings.len()), (200, 101));
    assert!(
        found.findings[100]
            .text
            .contains("More than 100 files of a")
    );
}

#[test]
fn long_paths_are_cut() {
    let gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let mut builder = tar::Builder::new(gzip);
    let mut header = tar::Header::new_gnu();
    header.set_size(1);
    header.set_entry_type(Regular);
    let path = format!("a-1.0.0/{}lib.rs", "folder/".repeat(MAX_PATH));
    builder
        .append_data(&mut header, path, b"x".as_slice())
        .unwrap();
    let content = builder.into_inner().unwrap().finish().unwrap();
    let Ok(files) = unpack(&content, &package("a", "1.0.0", &content)) else {
        panic!("can't be unpacked");
    };
    assert!(files.files.is_empty());
    let (path, reason) = &files.odd[0];
    assert!(path.len() < MAX_PATH + 10);
    assert_eq!(*reason, "the path is too long");
}

#[test]
fn two_names_for_the_same_file_are_noticed() {
    let names = ["a-1.0.0/src/lib.rs", "a-1.0.0/src/.//lib.rs"];
    for (first, second) in [(names[0], names[1]), (names[1], names[0])] {
        let content = archive(&[(first, Regular, b"x"), (second, Regular, b"y")]);
        let Ok(files) = unpack(&content, &package("a", "1.0.0", &content)) else {
            panic!("can't be unpacked");
        };
        assert_eq!(files.odd, [("src/lib.rs".into(), "twice in the archive")]);
        assert_eq!(files.files.len(), 1);
    }
}

#[test]
fn an_archive_that_unpacks_to_too_much_is_refused() {
    let zeros = vec![0; MAX_UNPACKED as usize / 2];
    let bomb = archive(&[
        ("a-1.0.0/one", Regular, &zeros),
        ("a-1.0.0/two", Regular, &zeros),
        ("a-1.0.0/three", Regular, b"x"),
    ]);
    let a = package("a", "1.0.0", &bomb);
    assert!(matches!(unpack(&bomb, &a), Err(Problem::Unreadable(_))));
}

#[cfg(unix)]
#[tokio::test]
async fn a_lock_file_that_is_a_link_is_named() {
    let temp = TempRepo::new();
    temp.write_file("a = 1", &lock(&[]));
    std::os::unix::fs::symlink("a = 1", temp.path().join("Cargo.lock")).unwrap();
    temp.commit("one");
    let repo = Repo::new(temp.path());
    let commit = repo.commit("HEAD").unwrap();
    let mut material = Material::default();
    add(
        &mut material,
        &repo,
        None,
        &commit,
        None,
        "http://127.0.0.1:1",
    )
    .await
    .unwrap();
    assert!(material.unread[0].starts_with("the packages in Cargo.lock (a link"));
}

#[test]
fn an_update_is_compared_with_the_version_right_before_it() {
    let old = ["2.0.0", "1.0.0-rc.1", "1.0.0-rc.10", "1.0.0-rc.2", "0.9.0"];
    let old = old.map(|version| package("a", version, b""));
    let found = |version: &str| {
        let found = before(&package("a", version, b""), &old);
        found.map(|package| package.version.clone())
    };
    assert_eq!(found("1.0.0-rc.3").unwrap(), "1.0.0-rc.2");
    assert_eq!(found("1.0.0").unwrap(), "1.0.0-rc.10");
    assert_eq!(found("0.1.0").unwrap(), "0.9.0");
    assert!(before(&package("b", "1.0.0", b""), &old).is_none());
}

#[tokio::test]
async fn an_unchanged_binary_is_named_too() {
    let server = MockServer::start().await;
    let old = archive(&[("a-1.0.0/tool.wasm", Regular, b"\0")]);
    let new = archive(&[("a-1.1.0/tool.wasm", Regular, b"\0")]);
    let (a1, a2) = (package("a", "1.0.0", &old), package("a", "1.1.0", &new));
    serve(&server, &a1, old).await;
    serve(&server, &a2, new).await;
    let old = lock(&[(&a1, CRATES_IO)]);
    let found = review(&server, &old, &lock(&[(&a2, CRATES_IO)])).await;
    assert_eq!(found.unread, ["crate a 1.1.0: tool.wasm (not text)"]);
    assert!(found.packages[0].incomplete);
}

#[test]
fn names_from_the_lock_file_cannot_leave_the_address() {
    let mut locked = Locked {
        name: "a".into(),
        version: "1.0.0".into(),
        source: Some(CRATES_IO.into()),
        checksum: Some("a".repeat(64)),
    };
    assert!(locked.package().is_some());
    locked.version = "../../x".into();
    assert!(locked.package().is_none());
}

#[tokio::test]
async fn vetted_crates_are_only_counted() {
    let server = MockServer::start().await;
    let content = archive(&[("a-1.0.0/lib.rs", Regular, b"x\n")]);
    let a = package("a", "1.0.0", &content);
    let vetted = package("b", "1.0.0", b"");
    serve(&server, &a, content).await;
    let new = lock(&[(&a, CRATES_IO), (&vetted, CRATES_IO)]);
    let unvetted = BTreeSet::from([a.clone()]);
    let found = review_unvetted(&server, &lock(&[]), &new, Some(&unvetted)).await;
    assert_eq!(found.packages.len(), 1);
    assert_eq!((found.dependencies, found.vetted), (1, 1));
    assert!(found.unread.is_empty());
}

#[test]
fn the_largest_crates_are_left_out_first() {
    let reading = |name: &str, size| {
        let package = package(name, "1.0.0", b"");
        (size, name.to_string(), package, Material::default())
    };
    let mut readings = [reading("a", 5), reading("b", 40), reading("c", 30)];
    let mut total = 75;
    drop_largest(&mut readings, &mut total, 40);
    assert_eq!(total, 35);
    let unread = readings.map(|(.., found)| found.unread.len());
    assert_eq!(unread, [0, 1, 0]);
}

#[cfg(target_os = "linux")]
#[test]
fn a_lock_file_whose_path_is_not_text_is_named() {
    use std::os::unix::ffi::OsStrExt;
    let temp = TempRepo::new();
    let folder = temp.path().join(std::ffi::OsStr::from_bytes(b"\xff"));
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("Cargo.lock"), lock(&[])).unwrap();
    temp.write_file(
        "tool/Cargo.lock",
        &lock(&[(&package("a", "1.0.0", b""), CRATES_IO)]),
    );
    temp.commit("one");
    let repo = Repo::new(temp.path());
    let (packages, broken) = locked(&repo, &repo.commit("HEAD").unwrap()).unwrap();
    assert_eq!(broken.len(), 1);
    // Findings name the file that has the package.
    assert_eq!(packages.values().next().unwrap(), "tool/Cargo.lock");
}
