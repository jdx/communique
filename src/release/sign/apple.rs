//! Apple's own tools, and the keys that they get.
//!
//! Passwords go to `security` through its standard input, never as an argument,
//! because every process on the computer can read arguments. The certificate and
//! the notary key are only on disk while a tool needs them as a file.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::Deserialize;
use tokio::io::AsyncWriteExt;

use crate::error::{Error, Result};

pub const CERTIFICATE: &str = "APPLE_CERTIFICATE";
pub const CERTIFICATE_PASSWORD: &str = "APPLE_CERTIFICATE_PASSWORD";
pub const NOTARY_KEY: &str = "APPLE_NOTARY_KEY";
pub const NOTARY_KEY_ID: &str = "APPLE_NOTARY_KEY_ID";
pub const NOTARY_ISSUER: &str = "APPLE_NOTARY_ISSUER";

/// How long a tool may take, except for waiting for Apple's check. A dialog that
/// nobody sees would otherwise block forever.
const TOOL_TIMEOUT: Duration = Duration::from_secs(300);
/// Apple's timestamp server doesn't always answer.
const TIMESTAMP_ATTEMPTS: u32 = 3;

/// No `Debug`, so that the values can't end up in a message by accident.
pub struct Keys {
    certificate: Vec<u8>,
    password: String,
    notary: Option<NotaryKey>,
}

struct NotaryKey {
    key: Vec<u8>,
    id: String,
    issuer: String,
}

impl Keys {
    /// Read the keys from the environment. A secret that isn't set arrives as an
    /// empty variable in GitHub Actions, so empty means missing.
    pub fn from_env(notarize: bool, env: impl Fn(&str) -> Option<String>) -> Result<Self> {
        let mut missing = Vec::new();
        let mut get = |name: &'static str| {
            let value = env(name).map(|value| value.trim_end_matches(['\r', '\n']).to_string());
            match value {
                Some(value) if !value.is_empty() => value,
                _ => {
                    missing.push(name);
                    String::new()
                }
            }
        };
        let certificate = get(CERTIFICATE);
        let password = get(CERTIFICATE_PASSWORD);
        let notary = notarize.then(|| (get(NOTARY_KEY), get(NOTARY_KEY_ID), get(NOTARY_ISSUER)));
        if !missing.is_empty() {
            return Err(Error::Sign(format!(
                "these keys are missing: {}. Nothing was signed",
                missing.join(", ")
            )));
        }
        if password.contains(['\n', '\r', '\0']) {
            return Err(Error::Sign(format!(
                "{CERTIFICATE_PASSWORD} has more than one line"
            )));
        }
        Ok(Self {
            certificate: from_base64(CERTIFICATE, &certificate)?,
            password,
            notary: match notary {
                Some((key, id, issuer)) => Some(NotaryKey {
                    key: if key.trim_start().starts_with("-----BEGIN") {
                        format!("{key}\n").into_bytes()
                    } else {
                        from_base64(NOTARY_KEY, &key)?
                    },
                    id,
                    issuer,
                }),
                None => None,
            },
        })
    }
}

fn from_base64(name: &str, value: &str) -> Result<Vec<u8>> {
    let value: String = value.split_whitespace().collect();
    // The reason isn't shown, because it would contain a part of the value.
    STANDARD
        .decode(value)
        .map_err(|_| Error::Sign(format!("{name} is not valid base64")))
}

/// The folder with Apple's tools. Tests use another one.
pub struct Tools {
    pub dir: PathBuf,
    /// The first pause before asking again for a timestamp.
    pub pause: Duration,
    /// How long deleting the keychain may take before only its file is removed.
    pub deletion_timeout: Duration,
}

impl Default for Tools {
    fn default() -> Self {
        Self {
            dir: "/usr/bin".into(),
            pause: Duration::from_secs(5),
            deletion_timeout: Duration::from_secs(30),
        }
    }
}

struct Output {
    success: bool,
    stdout: String,
    stderr: String,
}

impl Output {
    fn text(&self) -> String {
        format!("{}\n{}", self.stderr.trim(), self.stdout.trim())
            .trim()
            .to_string()
    }

    fn ok(self, what: &str) -> Result<Self> {
        if self.success {
            Ok(self)
        } else {
            Err(Error::Sign(format!("{what} failed: {}", self.text())))
        }
    }
}

macro_rules! args {
    ($($arg:expr),* $(,)?) => {
        [$(std::ffi::OsString::from($arg)),*]
    };
}

impl Tools {
    async fn run(
        &self,
        tool: &str,
        args: impl IntoIterator<Item = std::ffi::OsString>,
        input: Option<&str>,
        timeout: Option<Duration>,
    ) -> Result<Output> {
        let mut command = tokio::process::Command::new(self.dir.join(tool));
        command
            .args(args)
            .stdin(if input.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        for name in [
            CERTIFICATE,
            CERTIFICATE_PASSWORD,
            NOTARY_KEY,
            NOTARY_KEY_ID,
            NOTARY_ISSUER,
        ] {
            command.env_remove(name);
        }
        let mut child = command
            .spawn()
            .map_err(|err| Error::Sign(format!("cannot run {tool}: {err}")))?;
        let stdin = child.stdin.take();
        let run = async {
            if let (Some(mut stdin), Some(input)) = (stdin, input) {
                stdin.write_all(input.as_bytes()).await?;
            }
            child.wait_with_output().await
        };
        let output = match timeout {
            Some(timeout) => tokio::time::timeout(timeout, run)
                .await
                .map_err(|_| Error::Sign(format!("{tool} did not finish in time")))?,
            None => run.await,
        }?;
        Ok(Output {
            success: output.status.success(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }

    /// Run one command of `security` that has a password in it.
    async fn security(&self, what: &str, command: &str, secrets: &[&str]) -> Result<()> {
        let mut output = self
            .run(
                "security",
                args!["-i"],
                Some(&format!("{command}\n")),
                Some(TOOL_TIMEOUT),
            )
            .await?;
        // `security` doesn't repeat its input today. This keeps it that way here.
        for secret in secrets {
            output.stderr = output
                .stderr
                .replace(&quoted(secret), "***")
                .replace(secret, "***");
        }
        output.stdout.clear();
        output.ok(what)?;
        Ok(())
    }

    pub async fn sign(
        &self,
        program: &Path,
        identifier: &str,
        entitlements: Option<&Path>,
        keychain: &Keychain<'_>,
        identity: &Identity,
    ) -> Result<()> {
        let mut args = args![
            "--force",
            "--sign",
            &identity.fingerprint,
            "--keychain",
            &keychain.path,
            // Apple's check requires both of them.
            "--options",
            "runtime",
            "--timestamp",
            "--identifier",
            identifier,
        ]
        .to_vec();
        if let Some(entitlements) = entitlements {
            args.extend(args!["--entitlements", entitlements]);
        }
        args.push(program.into());
        for attempt in 1.. {
            let output = self
                .run("codesign", args.clone(), None, Some(TOOL_TIMEOUT))
                .await?;
            if !output.success
                && attempt < TIMESTAMP_ATTEMPTS
                && output.stderr.to_lowercase().contains("timestamp")
            {
                eprintln!("Apple's timestamp server did not answer, trying again");
                tokio::time::sleep(self.pause * attempt).await;
                continue;
            }
            let chain = output.stderr.contains("unable to build chain");
            return match output.ok(&format!("signing {}", program.display())) {
                Err(Error::Sign(message)) if chain => Err(Error::Sign(format!(
                    "{message}\nThe .p12 file probably needs Apple's intermediate certificate too"
                ))),
                result => result.map(|_| ()),
            };
        }
        unreachable!("the last attempt returns")
    }

    pub async fn verify(&self, program: &Path) -> Result<()> {
        self.run(
            "codesign",
            args![
                "--verify",
                "--strict",
                "--all-architectures",
                "--verbose=2",
                program
            ],
            None,
            Some(TOOL_TIMEOUT),
        )
        .await?
        .ok(&format!(
            "checking the signature of {} with codesign --verify",
            program.display()
        ))?;
        Ok(())
    }

    /// Check what is in the signature, and return its fingerprint (the cdhash).
    ///
    /// Without this, a mistake would only show after minutes, as a rejection by Apple.
    pub async fn inspect(
        &self,
        program: &Path,
        identifier: &str,
        entitlements: Option<&Path>,
    ) -> Result<String> {
        let details = self
            .run(
                "codesign",
                args!["--display", "--verbose=4", program],
                None,
                Some(TOOL_TIMEOUT),
            )
            .await?
            .ok(&format!("reading the signature of {}", program.display()))?
            .stderr;
        let value = |key: &str| {
            details
                .lines()
                .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
        };
        let wrong = |what: String| Err(Error::Sign(format!("{}: {what}", program.display())));
        if value("Identifier") != Some(identifier) {
            return wrong(format!("the signature doesn't have the name {identifier}"));
        }
        let runtime = details.lines().any(|line| {
            line.split_once("flags=")
                .is_some_and(|(_, flags)| flags.split(' ').next().unwrap().contains("runtime"))
        });
        if !runtime {
            return wrong("the signature is without the hardened runtime".into());
        }
        if value("Timestamp").is_none() {
            return wrong("the signature is without a timestamp from Apple".into());
        }
        if let Some(entitlements) = entitlements {
            let signed = self
                .run(
                    "codesign",
                    args!["--display", "--entitlements", "-", "--xml", program],
                    None,
                    Some(TOOL_TIMEOUT),
                )
                .await?
                .ok("reading the entitlements")?
                .stdout;
            let expected = std::fs::read_to_string(entitlements).map_err(|err| {
                Error::Sign(format!("cannot read {}: {err}", entitlements.display()))
            })?;
            if self.plist(&signed).await? != self.plist(&expected).await? {
                return wrong(format!(
                    "the signed program doesn't have the entitlements of {}",
                    entitlements.display()
                ));
            }
        }
        match value("CDHash") {
            Some(hash) => Ok(hash.to_string()),
            None => wrong("the signature has no fingerprint".into()),
        }
    }

    /// A plist in one fixed form, so that two of them can be compared.
    async fn plist(&self, xml: &str) -> Result<String> {
        Ok(self
            .run(
                "plutil",
                args!["-convert", "xml1", "-o", "-", "-"],
                Some(xml.trim_end_matches('\0')),
                Some(TOOL_TIMEOUT),
            )
            .await?
            .ok("reading the entitlements")?
            .stdout)
    }

    /// Have Apple check all programs in `programs`, in one request.
    ///
    /// Returns Apple's number for the request.
    pub async fn notarize(
        &self,
        programs: &Path,
        keys: &Keys,
        timeout: &str,
        work: &Path,
    ) -> Result<String> {
        let Some(notary) = &keys.notary else {
            return Err(Error::Sign("the notary key is missing".into()));
        };
        // notarytool takes no single programs. Apple's approval belongs to the
        // fingerprint of a program, so a copy in a zip file is as good.
        let zip = work.join("programs.zip");
        self.run(
            "ditto",
            args!["-c", "-k", "--norsrc", "--noextattr", programs, &zip],
            None,
            Some(TOOL_TIMEOUT),
        )
        .await?
        .ok("packing the programs for Apple")?;

        let key = tempfile::Builder::new()
            .prefix("notary-key")
            .suffix(".p8")
            .tempfile_in(work)?;
        std::fs::write(key.path(), &notary.key)?;
        let login = args![
            "--key",
            key.path(),
            "--key-id",
            &notary.id,
            "--issuer",
            &notary.issuer,
        ];
        let mut args = args!["notarytool", "submit", &zip].to_vec();
        args.extend(login.clone());
        args.extend(args![
            "--output-format",
            "json",
            "--timeout",
            timeout,
            "--wait"
        ]);
        let output = self.run("xcrun", args, None, None).await?;

        #[derive(Deserialize)]
        struct Submission {
            id: String,
            #[serde(default)]
            status: String,
        }
        // The exit code alone says too little: it can be 0 for a rejected program.
        let Ok(submission) = serde_json::from_str::<Submission>(&output.stdout) else {
            return Err(Error::Sign(format!(
                "sending the programs to Apple failed: {}",
                output.text()
            )));
        };
        if output.success && submission.status == "Accepted" {
            return Ok(submission.id);
        }
        let mut args = args!["notarytool", "log", &submission.id].to_vec();
        args.extend(login);
        let log = self.run("xcrun", args, None, Some(TOOL_TIMEOUT)).await;
        let log = match log {
            Ok(log) => log.text(),
            Err(err) => err.to_string(),
        };
        let status = match submission.status.as_str() {
            "" => "no answer",
            status => status,
        };
        Err(Error::Sign(format!(
            "Apple did not accept the programs: {status}, submission {}\n{}\nApple's log:\n{log}",
            submission.id,
            output.stderr.trim(),
        )))
    }
}

/// A certificate with its key.
#[derive(Debug, PartialEq, Eq)]
pub struct Identity {
    pub fingerprint: String,
    pub name: String,
}

/// A keychain for this run only. It is deleted when the value goes away, also
/// after an error.
pub struct Keychain<'a> {
    tools: &'a Tools,
    path: PathBuf,
}

impl Drop for Keychain<'_> {
    fn drop(&mut self) {
        // This also takes it off the list of keychains.
        let deletion = std::process::Command::new(self.tools.dir.join("security"))
            .arg("delete-keychain")
            .arg(&self.path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        if let Ok(mut deletion) = deletion {
            let start = std::time::Instant::now();
            while matches!(deletion.try_wait(), Ok(None)) {
                if start.elapsed() > self.tools.deletion_timeout {
                    let _ = deletion.kill();
                    let _ = deletion.wait();
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        if self.path.exists() {
            eprintln!(
                "warning: cannot delete the temporary keychain, removing its file {}",
                self.path.display()
            );
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

impl<'a> Keychain<'a> {
    /// Create a keychain in `work` that holds only this certificate.
    pub async fn create(tools: &'a Tools, work: &Path, keys: &Keys) -> Result<Self> {
        let mut random = [0u8; 32];
        getrandom::fill(&mut random)
            .map_err(|err| Error::Sign(format!("cannot make a random password: {err}")))?;
        let password: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
        let keychain = Self {
            tools,
            path: work.join("communique.keychain-db"),
        };
        let path = quoted(&keychain.path.to_string_lossy());
        let secrets = [password.as_str(), keys.password.as_str()];
        tools
            .security(
                "creating the temporary keychain",
                &format!("create-keychain -p {password} {path}"),
                &secrets,
            )
            .await?;
        // Without this it locks itself after five minutes.
        tools
            .security(
                "changing the temporary keychain",
                &format!("set-keychain-settings {path}"),
                &secrets,
            )
            .await?;

        let certificate = tempfile::Builder::new()
            .prefix("certificate")
            .suffix(".p12")
            .tempfile_in(work)?;
        std::fs::write(certificate.path(), &keys.certificate)?;
        let imported = tools
            .security(
                &format!("importing the certificate from {CERTIFICATE}"),
                &format!(
                    "import {} -k {path} -f pkcs12 -P {} -T /usr/bin/codesign",
                    quoted(&certificate.path().to_string_lossy()),
                    quoted(&keys.password),
                ),
                &secrets,
            )
            .await;
        certificate.close()?;
        imported?;
        // Lets codesign use the key without asking in a dialog.
        tools
            .security(
                "giving codesign access to the certificate",
                &format!("set-key-partition-list -S apple-tool:,apple: -s -k {password} {path}"),
                &secrets,
            )
            .await?;
        keychain.add_to_search_list().await?;
        Ok(keychain)
    }

    /// codesign looks for Apple's intermediate certificate only in keychains on
    /// this list.
    async fn add_to_search_list(&self) -> Result<()> {
        let listed = self
            .tools
            .run(
                "security",
                args!["list-keychains", "-d", "user"],
                None,
                Some(TOOL_TIMEOUT),
            )
            .await?
            .ok("reading the list of keychains")?
            .stdout;
        let mut args = args!["list-keychains", "-d", "user", "-s"].to_vec();
        args.extend(
            listed
                .lines()
                .map(|line| line.trim().trim_matches('"').into())
                .filter(|path: &std::ffi::OsString| !path.is_empty()),
        );
        args.push(self.path.clone().into());
        self.tools
            .run("security", args, None, Some(TOOL_TIMEOUT))
            .await?
            .ok("changing the list of keychains")?;
        Ok(())
    }

    /// The certificate with this name or fingerprint.
    pub async fn identity(&self, wanted: &str) -> Result<Identity> {
        // Without `-v`, which hides certificates that this computer doesn't trust.
        let output = self
            .tools
            .run(
                "security",
                args!["find-identity", "-p", "codesigning", &self.path],
                None,
                Some(TOOL_TIMEOUT),
            )
            .await?
            .ok("reading the certificate")?;
        choose_identity(&output.stdout, wanted)
    }
}

/// Reads lines such as `1) A1B2... "Developer ID Application: Name (TEAM)"`.
/// Problems with a certificate follow in brackets.
pub fn choose_identity(listed: &str, wanted: &str) -> Result<Identity> {
    let mut identities: Vec<(Identity, &str)> = Vec::new();
    for line in listed.lines() {
        let Some((_, rest)) = line.split_once(") ") else {
            continue;
        };
        if let Some((fingerprint, rest)) = rest.split_once(" \"")
            && let Some((name, problem)) = rest.rsplit_once('"')
            && !identities
                .iter()
                .any(|(known, _)| known.fingerprint == fingerprint)
        {
            identities.push((
                Identity {
                    fingerprint: fingerprint.to_string(),
                    name: name.to_string(),
                },
                problem,
            ));
        }
    }
    let fingerprint: String = wanted
        .chars()
        .filter(|c| !matches!(c, ':' | ' '))
        .collect::<String>()
        .to_uppercase();
    let names = identities
        .iter()
        .map(|(identity, _)| format!("\"{}\" ({})", identity.name, identity.fingerprint))
        .collect::<Vec<_>>()
        .join(", ");
    identities
        .retain(|(identity, _)| identity.name == wanted || identity.fingerprint == fingerprint);
    if identities.len() > 1 {
        return Err(Error::Sign(format!(
            "there is more than one certificate \"{wanted}\". Use its fingerprint instead: {names}"
        )));
    }
    match identities.pop() {
        Some((_, problem)) if problem.contains("EXPIRED") || problem.contains("REVOKED") => {
            Err(Error::Sign(format!(
                "the certificate \"{wanted}\" can't be used anymore: {}",
                problem.trim()
            )))
        }
        Some((identity, _)) => Ok(identity),
        None => Err(Error::Sign(format!(
            "{CERTIFICATE} has no certificate for signing called \"{wanted}\". It has: {}",
            if names.is_empty() { "none" } else { &names }
        ))),
    }
}

/// A word for the commands that `security -i` reads.
fn quoted(word: &str) -> String {
    format!("\"{}\"", word.replace('\\', "\\\\").replace('"', "\\\""))
}
