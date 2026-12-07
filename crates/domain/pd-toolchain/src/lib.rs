//! The toolchains the Runtime Manager knows, and how to read their versions.
//!
//! A [`Toolchain`] names a program family (Git, Node.js, Python, …) and the
//! commands that ask it for its version, in the order to try them: `python3`
//! before `python`, `npm.cmd` on Windows, where programs started without a
//! shell do not find `.cmd` files. [`Toolchain::interpret`] turns what a
//! probe printed into a [`Detection`]; [`Version::parse`] finds the version
//! in output as different as `v20.11.1`, `go version go1.22.1 linux/amd64`
//! and `openjdk version "21.0.2" 2024-01-16`.
//!
//! Pure: running the probes is the application's job, through an
//! `ExecutionEnvironment`, so the same catalogue serves this device, the
//! remote gateway and later PRoot.

#![forbid(unsafe_code)]

use std::fmt;

/// A version number: the first `major.minor[.patch]` in a program's output.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub struct Version {
    pub major: u32,
    pub minor: u32,
    pub patch: Option<u32>,
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.patch {
            Some(p) => write!(f, "{}.{}.{p}", self.major, self.minor),
            None => write!(f, "{}.{}", self.major, self.minor),
        }
    }
}

/// Leading digits of `s` as a number, and the rest.
fn number(s: &str) -> Option<(u32, &str)> {
    let end = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    let n = s[..end].parse().ok()?;
    Some((n, &s[end..]))
}

impl Version {
    /// Reads one word: optional letters (`v`, `go`), then `major.minor`,
    /// then optionally `.patch`; anything after is ignored (`-4ubuntu3`,
    /// `_392`, `"`).
    fn from_word(word: &str) -> Option<Self> {
        let w = word
            .trim_matches(|c: char| !c.is_ascii_alphanumeric())
            .trim_start_matches(|c: char| c.is_ascii_alphabetic());
        let (major, rest) = number(w)?;
        let (minor, rest) = number(rest.strip_prefix('.')?)?;
        let patch = rest.strip_prefix('.').and_then(number).map(|(p, _)| p);
        Some(Self {
            major,
            minor,
            patch,
        })
    }

    /// The first version in `text`. Words without a dot (dates, years)
    /// never count.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        text.split(|c: char| c.is_whitespace() || c == '(' || c == ',')
            .find_map(Self::from_word)
    }
}

/// What a probe found.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case", tag = "status")]
pub enum Detection {
    /// The program ran. The version is `None` when its output had none.
    Found {
        /// The command that answered (`python3`, `npm.cmd`).
        program: String,
        version: Option<Version>,
        /// Its first line of output, shortened.
        line: String,
    },
    /// No candidate program exists.
    Missing,
    /// A program exists but did not answer properly.
    Failed(String),
}

impl Detection {
    #[must_use]
    pub fn is_found(&self) -> bool {
        matches!(self, Self::Found { .. })
    }
}

/// Longest output line kept in a [`Detection`].
pub const MAX_LINE: usize = 120;

/// One way to ask for the version.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Probe {
    pub program: &'static str,
    pub args: &'static [&'static str],
}

/// What a toolchain is for, to group the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    VersionControl,
    Language,
    PackageManager,
    Build,
}

impl fmt::Display for Category {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::VersionControl => "Version control",
            Self::Language => "Language",
            Self::PackageManager => "Package manager",
            Self::Build => "Build tool",
        })
    }
}

/// A program family the Runtime Manager looks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Toolchain {
    /// Stable identifier (`node`).
    pub id: &'static str,
    /// Shown to the user (`Node.js`).
    pub name: &'static str,
    pub category: Category,
    /// Tried in order until one exists.
    pub probes: &'static [Probe],
}

const fn probe(program: &'static str, args: &'static [&'static str]) -> Probe {
    Probe { program, args }
}

const V: &[&str] = &["--version"];

/// Everything the Runtime Manager looks for, in display order.
pub const CATALOGUE: &[Toolchain] = &[
    Toolchain {
        id: "git",
        name: "Git",
        category: Category::VersionControl,
        probes: &[probe("git", V)],
    },
    Toolchain {
        id: "python",
        name: "Python",
        category: Category::Language,
        probes: &[probe("python3", V), probe("python", V), probe("py", V)],
    },
    Toolchain {
        id: "node",
        name: "Node.js",
        category: Category::Language,
        probes: &[probe("node", V)],
    },
    Toolchain {
        id: "rustc",
        name: "Rust",
        category: Category::Language,
        probes: &[probe("rustc", V)],
    },
    Toolchain {
        id: "go",
        name: "Go",
        category: Category::Language,
        probes: &[probe("go", &["version"])],
    },
    // `java -version` writes to standard error.
    Toolchain {
        id: "java",
        name: "Java",
        category: Category::Language,
        probes: &[probe("java", &["-version"])],
    },
    Toolchain {
        id: "pip",
        name: "pip",
        category: Category::PackageManager,
        probes: &[probe("pip3", V), probe("pip", V)],
    },
    Toolchain {
        id: "npm",
        name: "npm",
        category: Category::PackageManager,
        probes: &[probe("npm", V), probe("npm.cmd", V)],
    },
    Toolchain {
        id: "cargo",
        name: "Cargo",
        category: Category::PackageManager,
        probes: &[probe("cargo", V)],
    },
    Toolchain {
        id: "cc",
        name: "C compiler",
        category: Category::Build,
        probes: &[probe("cc", V), probe("gcc", V), probe("clang", V)],
    },
    Toolchain {
        id: "make",
        name: "Make",
        category: Category::Build,
        probes: &[probe("make", V)],
    },
    Toolchain {
        id: "cmake",
        name: "CMake",
        category: Category::Build,
        probes: &[probe("cmake", V)],
    },
];

/// The catalogue entry with this id.
#[must_use]
pub fn find(id: &str) -> Option<&'static Toolchain> {
    CATALOGUE.iter().find(|t| t.id == id)
}

fn first_line(text: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    let mut out: String = line
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_LINE)
        .collect();
    if line.chars().count() > MAX_LINE {
        out.push('…');
    }
    out
}

/// The exit code for a program that cannot be found.
pub const COMMAND_NOT_FOUND: i32 = 127;

impl Toolchain {
    /// What a probe's run means: `code` and its output.
    #[must_use]
    pub fn interpret(
        &self,
        program: &str,
        code: Option<i32>,
        stdout: &[u8],
        stderr: &[u8],
    ) -> Detection {
        let out = String::from_utf8_lossy(stdout);
        let err = String::from_utf8_lossy(stderr);
        // Some programs answer on standard error (java).
        let text = if out.trim().is_empty() { &err } else { &out };
        match code {
            Some(0) => Detection::Found {
                program: program.to_owned(),
                version: Version::parse(text),
                line: first_line(text),
            },
            // "Command not found" (POSIX): what a shell, or `env` starting
            // the program inside a PRoot guest, answers for a program that
            // is not there.
            Some(COMMAND_NOT_FOUND) => Detection::Missing,
            Some(c) => {
                let why = first_line(&err);
                Detection::Failed(if why.is_empty() {
                    format!("{program} exited with code {c}")
                } else {
                    format!("{program} exited with code {c}: {why}")
                })
            }
            None => Detection::Failed(format!("{program} was stopped by a signal")),
        }
    }
}

#[cfg(test)]
mod tests;
