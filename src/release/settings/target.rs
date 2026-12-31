//! Platforms to build for, and which runner can build or run what.

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    Linux,
    Macos,
    Windows,
    Freebsd,
    Other,
    /// Something that runs everywhere.
    Any,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Libc {
    Gnu,
    Musl,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arch {
    X86_64,
    X86,
    Arm64,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub name: String,
    /// The two words as the name has them.
    pub os: String,
    pub arch: String,
    pub family: Family,
    pub cpu: Arch,
    pub libc: Option<Libc>,
    /// Rust's own name for it, such as `x86_64-unknown-linux-gnu`.
    pub triple: bool,
}

/// First words of `os-arch` names.
const SYSTEMS: &[&str] = &[
    "linux",
    "darwin",
    "macos",
    "windows",
    "freebsd",
    "netbsd",
    "openbsd",
    "dragonfly",
    "illumos",
    "solaris",
    "android",
    "ios",
    "aix",
    "plan9",
    "wasip1",
];

fn family(word: &str) -> Option<Family> {
    Some(match word {
        "linux" => Family::Linux,
        "darwin" | "macos" => Family::Macos,
        "windows" => Family::Windows,
        "freebsd" => Family::Freebsd,
        _ if SYSTEMS.contains(&word) => Family::Other,
        _ => return None,
    })
}

fn cpu(word: &str) -> Arch {
    match word {
        "x86_64" | "amd64" | "x64" => Arch::X86_64,
        "i386" | "i586" | "i686" | "386" | "x86" => Arch::X86,
        "aarch64" | "arm64" => Arch::Arm64,
        _ => Arch::Other,
    }
}

impl Target {
    /// `Err` holds what is wrong with the name.
    pub fn parse(name: &str) -> Result<Self, String> {
        let words: Vec<_> = name.split('-').collect();
        if !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
            || words.iter().any(|word| word.is_empty())
        {
            return Err("it may only have letters, digits, `_`, `.` and single `-`".into());
        }
        let new = |os: &str, arch: &str, family, libc, triple| Self {
            name: name.to_string(),
            os: os.to_string(),
            arch: arch.to_string(),
            family,
            cpu: cpu(arch),
            libc,
            triple,
        };
        match words[..] {
            ["any"] => Ok(new("any", "any", Family::Any, None, false)),
            [os, arch] if family(os).is_some() => {
                Ok(new(os, arch, family(os).unwrap(), None, false))
            }
            // `aarch64-apple-darwin`, `x86_64-pc-windows-msvc` and so on. The
            // first word that names a system decides.
            [arch, _, ..] if family(arch).is_none() => {
                let os = words[1..].iter().find(|word| family(word).is_some());
                let libc = match words.last() {
                    Some(abi) if abi.starts_with("gnu") => Some(Libc::Gnu),
                    Some(abi) if abi.starts_with("musl") => Some(Libc::Musl),
                    _ => None,
                };
                match os {
                    // Rust also has short ones, such as `wasm32-wasip1`.
                    Some(os) if words.len() >= 3 || arch.starts_with("wasm") => {
                        let family = family(os).unwrap();
                        let libc = libc.filter(|_| family == Family::Linux);
                        Ok(new(os, arch, family, libc, true))
                    }
                    Some(os) => Err(format!(
                        "the system comes first in the short form: `{os}-{arch}`"
                    )),
                    None => Ok(new(
                        words[1..].last().unwrap(),
                        arch,
                        Family::Other,
                        None,
                        true,
                    )),
                }
            }
            _ => Err("it is none of the three kinds of names".into()),
        }
    }

    pub fn is_msvc(&self) -> bool {
        self.triple && self.name.ends_with("-msvc")
    }
}

/// A key of `on`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Selector {
    Family(Family),
    Linux(Libc),
    Exact(String),
}

pub const SELECTORS: &[&str] = &[
    "linux",
    "macos",
    "windows",
    "freebsd",
    "linux-gnu",
    "linux-musl",
];

impl Selector {
    pub fn parse(text: &str) -> Self {
        match text {
            "linux" => Self::Family(Family::Linux),
            "macos" => Self::Family(Family::Macos),
            "windows" => Self::Family(Family::Windows),
            "freebsd" => Self::Family(Family::Freebsd),
            "linux-gnu" => Self::Linux(Libc::Gnu),
            "linux-musl" => Self::Linux(Libc::Musl),
            exact => Self::Exact(exact.to_string()),
        }
    }

    pub fn matches(&self, target: &Target) -> bool {
        match self {
            Self::Family(family) => target.family == *family,
            Self::Linux(libc) => target.family == Family::Linux && target.libc == Some(*libc),
            Self::Exact(name) => target.name == *name,
        }
    }

    /// The more exact one wins.
    pub fn rank(&self) -> u8 {
        match self {
            Self::Family(_) => 0,
            Self::Linux(_) => 1,
            Self::Exact(_) => 2,
        }
    }
}

/// A GitHub runner: one label, or several that must all fit.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(untagged)]
pub enum Runner {
    One(String),
    Labels(Vec<String>),
}

impl fmt::Display for Runner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::One(name) => f.write_str(name),
            Self::Labels(labels) => write!(f, "[{}]", labels.join(", ")),
        }
    }
}

impl Runner {
    pub fn default_for(family: Family) -> Option<Self> {
        let name = match family {
            Family::Linux => "ubuntu-latest",
            Family::Macos => "macos-latest",
            Family::Windows => "windows-latest",
            Family::Freebsd | Family::Other | Family::Any => return None,
        };
        Some(Self::One(name.into()))
    }

    /// System and processor of GitHub's own runners. Nothing is known about
    /// others, whatever they are called.
    fn machine(&self) -> Option<(Family, Arch)> {
        let Self::One(name) = self else {
            return None;
        };
        let (system, rest) = name.split_once('-')?;
        let arm = rest.ends_with("-arm");
        let version = rest.trim_end_matches("-arm").trim_end_matches("-intel");
        let is_version = version == "latest"
            || version.starts_with(|c: char| c.is_ascii_digit())
                && version.chars().all(|c| c.is_ascii_digit() || c == '.');
        if !is_version {
            return None;
        }
        Some(match system {
            "ubuntu" if arm => (Family::Linux, Arch::Arm64),
            "ubuntu" => (Family::Linux, Arch::X86_64),
            "windows" if arm => (Family::Windows, Arch::Arm64),
            "windows" => (Family::Windows, Arch::X86_64),
            "macos" if rest.ends_with("-intel") || version == "13" => (Family::Macos, Arch::X86_64),
            "macos" => (Family::Macos, Arch::Arm64),
            _ => return None,
        })
    }

    /// Whether it can execute a program for this target. `None` when that
    /// depends on a runner that isn't GitHub's.
    pub fn can_run(&self, target: &Target) -> Option<bool> {
        if target.family == Family::Any {
            return Some(true);
        }
        let (family, arch) = self.machine()?;
        let same_cpu = match (arch, target.cpu) {
            // 32-bit programs run there, but one for glibc needs the 32-bit
            // glibc, which isn't installed.
            (Arch::X86_64, Arch::X86) => target.libc != Some(Libc::Gnu),
            (arch, cpu) => arch == cpu || (target.arch == "universal" && family == Family::Macos),
        };
        Some(family == target.family && same_cpu)
    }

    /// Whether plain cargo can build for the target without a compiler or
    /// linker for another platform. `None` as above.
    pub fn cargo_builds(&self, target: &Target) -> Option<bool> {
        let (family, arch) = self.machine()?;
        Some(match target.family {
            Family::Linux => family == Family::Linux && arch == target.cpu,
            // Apple's and Microsoft's own tools build for both processors.
            Family::Macos => family == Family::Macos,
            Family::Windows if target.is_msvc() => family == Family::Windows,
            // `x86_64-pc-windows-gnu` needs MinGW, wherever it is built.
            _ => false,
        })
    }

    pub fn has_docker(&self) -> Option<bool> {
        self.machine().map(|(family, _)| family == Family::Linux)
    }
}
