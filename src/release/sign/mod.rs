//! `release sign`: sign the macOS programs in finished archives.
//!
//! It runs in a job of its own, so the job that builds never has Apple's keys.
//! An archive is only replaced once everything has worked, including Apple's
//! check of all programs.

mod apple;
mod archive;

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::error::{Error, Result};
use apple::{Keychain, Keys, Tools};
use archive::{Archive, is_macho};

pub struct SignOptions {
    pub archives: Vec<PathBuf>,
    /// Programs that every archive must have.
    pub bins: Vec<String>,
    pub identity: String,
    /// Such as `com.example.{{ bin_name }}`.
    pub identifier: String,
    pub entitlements: Option<PathBuf>,
    pub notarize: bool,
    pub timeout: String,
}

/// What was signed. Printed as JSON with `--json`.
#[derive(Debug, Serialize)]
pub struct Signed {
    /// Apple's number for the check.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub submission: Option<String>,
    pub archives: Vec<SignedArchive>,
}

#[derive(Debug, Serialize)]
pub struct SignedArchive {
    pub path: PathBuf,
    pub sha256: String,
    pub programs: Vec<SignedProgram>,
}

#[derive(Debug, Serialize)]
pub struct SignedProgram {
    pub path: String,
    pub identifier: String,
    pub cdhash: String,
}

impl Signed {
    /// The text goes to stderr, so stdout holds nothing but the JSON.
    pub fn print(&self, json: bool) -> Result<()> {
        for archive in &self.archives {
            for program in &archive.programs {
                eprintln!(
                    "Signed {} in {} as {}",
                    program.path,
                    archive.path.display(),
                    program.identifier
                );
            }
        }
        match &self.submission {
            Some(id) => eprintln!("Apple accepted the programs, submission {id}"),
            None => eprintln!("Apple did not check the programs, because of --no-notarize"),
        }
        if json {
            println!("{}", serde_json::to_string(self)?);
        }
        Ok(())
    }
}

/// Sign with Apple's tools and the keys from the environment.
///
/// Everything temporary is deleted when the work ends, also when it is stopped:
/// GitHub cancels a job with these signals.
pub async fn sign(options: &SignOptions) -> Result<Signed> {
    if !cfg!(target_os = "macos") {
        return Err(Error::Sign(
            "release sign uses Apple's tools and only works on a Mac".into(),
        ));
    }
    // Before any work: a signal without a handler would end the program at once
    // and leave the temporary files behind.
    let stopped = stop_signal()?;
    let keys = Keys::from_env(options.notarize, |name| std::env::var(name).ok())?;
    let tools = Tools::default();
    tokio::select! {
        biased;
        () = stopped => Err(Error::Sign("stopped. No archive was changed".into())),
        result = sign_with(options, &keys, &tools) => result,
    }
}

/// Handle the signals that stop a program, from now on. The result ends with the
/// first of them.
#[cfg(unix)]
fn stop_signal() -> Result<impl Future<Output = ()>> {
    use tokio::signal::unix::{SignalKind, signal};
    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut terminate = signal(SignalKind::terminate())?;
    let mut hangup = signal(SignalKind::hangup())?;
    Ok(async move {
        tokio::select! {
            _ = interrupt.recv() => (),
            _ = terminate.recv() => (),
            _ = hangup.recv() => (),
        }
    })
}

#[cfg(not(unix))]
fn stop_signal() -> Result<impl Future<Output = ()>> {
    Ok(std::future::pending())
}

/// A program that was taken out of an archive.
struct Program {
    index: usize,
    file: PathBuf,
    identifier: String,
    cdhash: String,
}

struct Input<'a> {
    path: &'a Path,
    /// The same without symlinks, so that the archive is replaced and not a link.
    real: PathBuf,
    archive: Archive,
    programs: Vec<Program>,
}

async fn sign_with(options: &SignOptions, keys: &Keys, tools: &Tools) -> Result<Signed> {
    check_options(options)?;
    // Only the current user can look into this folder. It goes away at the end.
    let work = tempfile::Builder::new()
        .prefix("communique-sign.")
        .tempdir()?;
    let programs = work.path().join("programs");
    let mut inputs = take_out(options, &programs)?;

    {
        let keychain = Keychain::create(tools, work.path(), keys).await?;
        let identity = keychain.identity(&options.identity).await?;
        eprintln!("Signing as {} ({})", identity.name, identity.fingerprint);
        let entitlements = options.entitlements.as_deref();
        for program in inputs.iter_mut().flat_map(|input| &mut input.programs) {
            tools
                .sign(
                    &program.file,
                    &program.identifier,
                    entitlements,
                    &keychain,
                    &identity,
                )
                .await?;
            program.cdhash = tools
                .inspect(&program.file, &program.identifier, entitlements)
                .await?;
        }
        // The keychain is deleted here, before the long wait for Apple.
    }

    let mut finished = Vec::new();
    for (number, input) in inputs.iter().enumerate() {
        let check = work.path().join(format!("check-{number}"));
        finished.push(pack(input, tools, &check).await?);
    }

    let submission = if options.notarize {
        eprintln!(
            "Waiting for Apple to check the programs, at most {}",
            options.timeout
        );
        Some(
            tools
                .notarize(&programs, keys, &options.timeout, work.path())
                .await?,
        )
    } else {
        None
    };

    let (files, checksums): (Vec<_>, Vec<_>) = finished.into_iter().unzip();
    replace_all(inputs.iter().map(|input| input.real.as_path()).zip(files))?;
    let mut archives = Vec::new();
    for (input, sha256) in inputs.into_iter().zip(checksums) {
        archives.push(SignedArchive {
            path: input.path.to_path_buf(),
            sha256,
            programs: input
                .programs
                .into_iter()
                .map(|program| SignedProgram {
                    path: input.archive.path(program.index).to_string(),
                    identifier: program.identifier,
                    cdhash: program.cdhash,
                })
                .collect(),
        });
    }
    Ok(Signed {
        submission,
        archives,
    })
}

/// Put the finished archives in place of the old ones: all of them or none.
fn replace_all<'a>(files: impl Iterator<Item = (&'a Path, tempfile::NamedTempFile)>) -> Result<()> {
    let mut replaced: Vec<(&Path, tempfile::NamedTempFile)> = Vec::new();
    for (path, file) in files {
        let result = keep_copy(path).and_then(|old| {
            file.persist(path)?;
            Ok(old)
        });
        match result {
            Ok(old) => replaced.push((path, old)),
            Err(err) => {
                let mut message = format!("cannot replace {}: {err}", path.display());
                for (path, old) in replaced {
                    if let Err(err) = old.persist(path) {
                        message.push_str(&format!(
                            "\nThe signed {} could not be changed back: {}",
                            path.display(),
                            err.error
                        ));
                        if let Ok((_, copy)) = err.file.keep() {
                            message.push_str(&format!(
                                ". The unsigned archive is in {}",
                                copy.display()
                            ));
                        }
                    }
                }
                return Err(Error::Sign(message));
            }
        }
    }
    Ok(())
}

/// A copy of an archive next to it, which goes away unless it is needed.
fn keep_copy(path: &Path) -> std::io::Result<tempfile::NamedTempFile> {
    let copy = temporary_file_beside(path)?;
    // Also copies the permissions.
    std::fs::copy(path, copy.path())?;
    Ok(copy)
}

fn temporary_file_beside(path: &Path) -> std::io::Result<tempfile::NamedTempFile> {
    let folder = match path.parent() {
        Some(folder) if !folder.as_os_str().is_empty() => folder,
        _ => Path::new("."),
    };
    tempfile::Builder::new()
        .prefix(".communique-sign.")
        .tempfile_in(folder)
}

fn check_options(options: &SignOptions) -> Result<()> {
    static TIMEOUT: LazyLock<Regex> = LazyLock::new(|| Regex::new("^[0-9]+[smh]$").unwrap());
    let wrong = |message: String| Err(Error::Sign(message));
    if options.archives.is_empty() {
        return wrong("name at least one archive".into());
    }
    if options.bins.is_empty() {
        return wrong("name at least one program to sign".into());
    }
    if options.identity.trim().is_empty() {
        return wrong("the name of the certificate is empty".into());
    }
    if !TIMEOUT.is_match(&options.timeout) {
        return wrong(format!(
            "the timeout must be a number with s, m or h, such as 30m, got: {}",
            options.timeout
        ));
    }
    for path in &options.archives {
        if !Archive::is_supported(path) {
            return wrong(format!(
                "{}: only .tar.gz and .tgz archives can be signed",
                path.display()
            ));
        }
    }
    if let Some(path) = &options.entitlements
        && !path.is_file()
    {
        return wrong(format!("{} doesn't exist", path.display()));
    }
    Ok(())
}

/// Copy the programs out of the archives. Nothing else is unpacked.
fn take_out<'a>(options: &'a SignOptions, programs: &Path) -> Result<Vec<Input<'a>>> {
    let mut inputs: Vec<Input> = Vec::new();
    let mut names: BTreeMap<String, String> = BTreeMap::new();
    for (number, path) in options.archives.iter().enumerate() {
        let wrong = |message: String| Error::Sign(format!("{}: {message}", path.display()));
        let real = path
            .canonicalize()
            .map_err(|err| wrong(format!("cannot open it: {err}")))?;
        for earlier in &inputs {
            if earlier.real == real {
                return Err(wrong("the archive is named twice".into()));
            }
        }
        let archive = Archive::read(path)?;
        let mut found: Vec<Program> = Vec::new();
        for bin in &options.bins {
            let index = archive.find(bin).map_err(|err| wrong(plain(err)))?;
            if found.iter().any(|program| program.index == index) {
                return Err(wrong(format!("{bin} is named twice")));
            }
            let contents = archive.contents(index);
            if !is_macho(contents) {
                return Err(wrong(format!("{bin} is not a macOS program")));
            }
            let name = archive.path(index).rsplit('/').next().unwrap_or_default();
            let identifier = identifier(&options.identifier, name)?;
            if let Some(other) = names.insert(identifier.clone(), name.to_string())
                && other != name
            {
                return Err(Error::Sign(format!(
                    "{other} and {name} would both be called {identifier}. \
                     Use {{{{ bin_name }}}} in the identifier"
                )));
            }
            let folder = programs
                .join(number.to_string())
                .join(found.len().to_string());
            std::fs::create_dir_all(&folder)?;
            let file = folder.join(name);
            std::fs::write(&file, contents)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755))?;
            }
            found.push(Program {
                index,
                file,
                identifier,
                cdhash: String::new(),
            });
        }
        for index in archive.files() {
            if is_macho(archive.contents(index))
                && !found.iter().any(|program| program.index == index)
            {
                eprintln!(
                    "warning: {} in {} is a macOS program too, but it isn't named and stays as it is",
                    archive.path(index),
                    path.display()
                );
            }
        }
        inputs.push(Input {
            path,
            real,
            archive,
            programs: found,
        });
    }
    Ok(inputs)
}

fn plain(err: Error) -> String {
    match err {
        Error::Sign(message) => message,
        err => err.to_string(),
    }
}

/// Fill in `{{ bin_name }}`, written as in the templates that communique will
/// use for all settings.
fn identifier(template: &str, bin_name: &str) -> Result<String> {
    static BIN_NAME: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\{\{\s*bin_name\s*\}\}").unwrap());
    static VALID: LazyLock<Regex> =
        LazyLock::new(|| Regex::new("^[A-Za-z0-9][A-Za-z0-9._-]*$").unwrap());
    let identifier = BIN_NAME.replace_all(template, regex::NoExpand(bin_name));
    if !VALID.is_match(&identifier) {
        return Err(Error::Sign(format!(
            "the identifier must be a name such as com.example.{{{{ bin_name }}}}, got: {identifier}"
        )));
    }
    Ok(identifier.into_owned())
}

/// Write the archive with the signed programs next to the old one, and check the
/// file that was written.
async fn pack(
    input: &Input<'_>,
    tools: &Tools,
    check: &Path,
) -> Result<(tempfile::NamedTempFile, String)> {
    let mut changes = BTreeMap::new();
    for program in &input.programs {
        changes.insert(program.index, std::fs::read(&program.file)?);
    }
    let packed = input.archive.replace(&changes)?;
    let mut file = temporary_file_beside(&input.real)?;
    file.write_all(&packed)?;
    file.as_file().sync_all()?;
    file.as_file()
        .set_permissions(std::fs::metadata(input.path)?.permissions())?;

    let new = Archive::read(file.path())?;
    input.archive.check_changes(&new, &changes)?;
    std::fs::create_dir(check)?;
    for (number, program) in input.programs.iter().enumerate() {
        let copy = check.join(number.to_string());
        std::fs::write(&copy, new.contents(program.index))?;
        tools.verify(&copy).await?;
    }
    let sha256 = Sha256::digest(&packed)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    Ok((file, sha256))
}

#[cfg(all(test, unix))]
mod tests;
