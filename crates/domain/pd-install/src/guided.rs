//! The guided set-up (U3): Ubuntu, then the Linux foundation, one item at a
//! time, into one root file system.
//!
//! Each item goes through the same six steps ([`StepKind`]): download,
//! check the download, install, check the install, configure, check the
//! configuration. Ubuntu's first four are the installer's own phases; a
//! package item's are `apt` runs in the guest. Every step is safe to run
//! again, so an interrupted set-up resumes by running the plan once more:
//! an item whose checks already pass is skipped.
//!
//! When a step fails, [`diagnose`] reads its output and names a known fix
//! (rewrite the name servers, finish an interrupted `dpkg`, …). The engine
//! tries a fix at most [`MAX_FIXES`] times per step before it stops and
//! asks the user.
//!
//! Pure: scripts and parsing only.

/// Fixes tried for one step before the set-up stops.
pub const MAX_FIXES: usize = 2;

/// The six steps of every item, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StepKind {
    Download,
    VerifyDownload,
    Install,
    VerifyInstall,
    Configure,
    VerifyConfigure,
}

impl StepKind {
    pub const ALL: [Self; 6] = [
        Self::Download,
        Self::VerifyDownload,
        Self::Install,
        Self::VerifyInstall,
        Self::Configure,
        Self::VerifyConfigure,
    ];

    /// What the user sees ("Checking the download").
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Download => "Downloading",
            Self::VerifyDownload => "Checking the download",
            Self::Install => "Installing",
            Self::VerifyInstall => "Checking the install",
            Self::Configure => "Setting the environment",
            Self::VerifyConfigure => "Checking the environment",
        }
    }

    /// 1-based position, for "step 3 of 6".
    #[must_use]
    pub fn number(self) -> usize {
        Self::ALL.iter().position(|&s| s == self).unwrap_or(0) + 1
    }
}

/// One check after an install: a command that must succeed. Its first line
/// of output is shown ("gcc (Ubuntu 13.3.0-6ubuntu2) 13.3.0").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Check {
    pub label: &'static str,
    pub script: &'static str,
}

/// What a set-up item is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemKind {
    /// The root file system itself, through the installer.
    System,
    /// Packages from Ubuntu's archive, through `apt`.
    Packages(&'static [&'static str]),
}

/// One item of the plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetupItem {
    /// Stable id (`java`), also in the profile file's name.
    pub id: &'static str,
    /// The name shown, such as "Java 21 (`OpenJDK`)".
    pub name: &'static str,
    pub kind: ItemKind,
    /// Must all pass after the install.
    pub checks: &'static [Check],
    /// Shell lines for `/etc/profile.d/pocketdev-<id>.sh`; may be empty.
    pub profile: &'static str,
    /// Run in a fresh login shell after configuring: proves every login
    /// sees the item's environment.
    pub profile_check: &'static str,
}

impl SetupItem {
    /// The profile file this item writes.
    #[must_use]
    pub fn profile_path(&self) -> String {
        format!("/etc/profile.d/pocketdev-{}.sh", self.id)
    }

    /// The packages, or none for the system.
    #[must_use]
    pub const fn packages(&self) -> &'static [&'static str] {
        match self.kind {
            ItemKind::System => &[],
            ItemKind::Packages(p) => p,
        }
    }
}

/// Debconf asks nothing; apt keeps quiet except for problems.
const APT: &str = "DEBIAN_FRONTEND=noninteractive apt-get -q -y --no-install-recommends";

/// The base system's environment, for every login: a UTF-8 locale, a
/// pager and an editor, and the user's own `bin` folders first.
const BASE_PROFILE: &str = r#"export LANG="${LANG:-C.UTF-8}"
export LC_ALL="${LC_ALL:-C.UTF-8}"
export PAGER="${PAGER:-less}"
export EDITOR="${EDITOR:-nano}"
case ":$PATH:" in *":$HOME/.local/bin:"*) ;; *) export PATH="$HOME/.local/bin:$PATH" ;; esac
"#;

/// The plan, in the order it runs: the system first, then the tools every
/// language needs, then the languages.
#[must_use]
#[allow(clippy::too_many_lines)] // data: one entry per item
pub fn plan() -> Vec<SetupItem> {
    vec![
        SetupItem {
            id: "system",
            name: "Ubuntu 24.04 LTS",
            kind: ItemKind::System,
            checks: &[
                Check {
                    label: "Ubuntu 24.04",
                    script: "grep -q 'VERSION_ID=\"24.04\"' /etc/os-release && grep PRETTY_NAME /etc/os-release",
                },
                Check {
                    label: "Package manager",
                    script: "apt-get --version | head -n 1",
                },
            ],
            profile: BASE_PROFILE,
            // A name resolves, and the package lists download: everything
            // after this needs both.
            profile_check: "test \"$LANG\" = C.UTF-8 && { getent hosts ports.ubuntu.com >/dev/null || getent hosts archive.ubuntu.com >/dev/null; }",
        },
        SetupItem {
            id: "core",
            name: "Core tools",
            kind: ItemKind::Packages(&[
                "ca-certificates",
                "curl",
                "wget",
                "git",
                "less",
                "nano",
                "unzip",
                "zip",
                "xz-utils",
                "file",
                "procps",
                "openssh-client",
            ]),
            checks: &[
                Check {
                    label: "git",
                    script: "git --version",
                },
                Check {
                    label: "curl",
                    script: "curl --version | head -n 1",
                },
            ],
            profile: "",
            profile_check: "command -v git >/dev/null",
        },
        SetupItem {
            id: "c-cpp",
            name: "C and C++",
            kind: ItemKind::Packages(&["build-essential", "gdb", "cmake", "pkg-config"]),
            checks: &[
                Check {
                    label: "gcc",
                    script: "gcc --version | head -n 1",
                },
                Check {
                    label: "g++",
                    script: "g++ --version | head -n 1",
                },
                Check {
                    label: "make",
                    script: "make --version | head -n 1",
                },
                Check {
                    label: "cmake",
                    script: "cmake --version | head -n 1",
                },
            ],
            profile: "export CC=\"${CC:-gcc}\"\nexport CXX=\"${CXX:-g++}\"\n",
            profile_check: "test \"$CC\" = gcc && test \"$CXX\" = g++",
        },
        SetupItem {
            id: "python",
            name: "Python 3",
            kind: ItemKind::Packages(&["python3", "python3-pip", "python3-venv", "python3-dev"]),
            checks: &[
                Check {
                    label: "python3",
                    script: "python3 --version",
                },
                Check {
                    label: "pip",
                    script: "python3 -m pip --version",
                },
                Check {
                    label: "venv",
                    script: "python3 -m venv --help >/dev/null && echo venv ready",
                },
            ],
            profile: "export PYTHONUNBUFFERED=1\n",
            profile_check: "test \"$PYTHONUNBUFFERED\" = 1 && command -v python3 >/dev/null",
        },
        SetupItem {
            id: "java",
            name: "Java 21 (OpenJDK)",
            kind: ItemKind::Packages(&["openjdk-21-jdk-headless"]),
            checks: &[
                Check {
                    label: "java",
                    script: "java -version 2>&1 | head -n 1",
                },
                Check {
                    label: "javac",
                    script: "javac -version 2>&1 | head -n 1",
                },
            ],
            profile: r#"export JAVA_HOME="/usr/lib/jvm/java-21-openjdk-$(dpkg --print-architecture)"
case ":$PATH:" in *":$JAVA_HOME/bin:"*) ;; *) export PATH="$JAVA_HOME/bin:$PATH" ;; esac
"#,
            profile_check: "test -x \"$JAVA_HOME/bin/javac\"",
        },
        SetupItem {
            id: "node",
            name: "Node.js",
            kind: ItemKind::Packages(&["nodejs", "npm"]),
            checks: &[
                Check {
                    label: "node",
                    script: "node --version",
                },
                Check {
                    label: "npm",
                    script: "npm --version",
                },
            ],
            // Global packages go to the user's folder, not the system's.
            profile: r#"export NPM_CONFIG_PREFIX="${NPM_CONFIG_PREFIX:-$HOME/.npm-global}"
case ":$PATH:" in *":$NPM_CONFIG_PREFIX/bin:"*) ;; *) export PATH="$NPM_CONFIG_PREFIX/bin:$PATH" ;; esac
"#,
            profile_check: "test -n \"$NPM_CONFIG_PREFIX\" && command -v node >/dev/null",
        },
    ]
}

/// Lists what `apt` would download for `packages`: one line per file,
/// `'url' name size hash`. Empty when everything is in the cache.
#[must_use]
pub fn print_uris_script(packages: &[&str]) -> String {
    format!("{APT} install --print-uris -qq {}", packages.join(" "))
}

/// Downloads `packages` and everything they need into apt's cache. apt
/// checks each file against the archive's signed index.
#[must_use]
pub fn download_script(packages: &[&str]) -> String {
    format!("{APT} install --download-only {}", packages.join(" "))
}

/// Installs `packages` from the cache.
#[must_use]
pub fn install_script(packages: &[&str]) -> String {
    format!("{APT} install {}", packages.join(" "))
}

/// The package lists, once per set-up.
pub const UPDATE_SCRIPT: &str = "DEBIAN_FRONTEND=noninteractive apt-get -q update";

/// Bytes in apt's cache (finished and partial downloads), for progress.
/// Runs after a pause, so polling it does not keep the guest busy.
pub const CACHE_BYTES_SCRIPT: &str =
    "sleep 1; du -sb /var/cache/apt/archives 2>/dev/null | cut -f1";

/// How many of `packages` are installed, for progress during an install.
#[must_use]
pub fn installed_count_script(packages: &[&str]) -> String {
    format!(
        "sleep 1; dpkg-query -W -f='${{db:Status-Abbrev}}\\n' {} 2>/dev/null | grep -c '^ii' || true",
        packages.join(" ")
    )
}

/// Reads PocketDev's profile files. Ubuntu's own loop in `/etc/profile`
/// skips a file when `[ -r ]` fails on it, which some proot builds get
/// wrong for files made after unpacking; reading them directly does not
/// depend on that. Each file is safe to read twice.
pub const SOURCE_LINE: &str =
    "for f in /etc/profile.d/pocketdev-*.sh; do . \"$f\"; done # pocketdev";

/// Writes the item's profile file, and makes sure logins (`/etc/profile`)
/// and the app's terminals (`/etc/bash.bashrc`, interactive shells that
/// are not logins) read PocketDev's profile files.
#[must_use]
pub fn configure_script(item: &SetupItem) -> String {
    use std::fmt::Write as _;
    let path = item.profile_path();
    let mut script = format!(
        "mkdir -p /etc/profile.d && cat > {path} <<'PDEOF'\n\
         # Written by PocketDev's set-up: {name}.\n\
         {profile}PDEOF\n\
         chmod 644 {path}\n",
        name = item.name,
        profile = item.profile,
    );
    for file in ["/etc/profile", "/etc/bash.bashrc"] {
        let _ = writeln!(
            script,
            "grep -qF -- '# pocketdev' {file} 2>/dev/null || printf '%s\\n' '{SOURCE_LINE}' >> {file}"
        );
    }
    script
}

/// Runs the item's profile check in a fresh login shell (bash, which the
/// app's terminals use).
#[must_use]
pub fn verify_configure_script(item: &SetupItem) -> String {
    let check = item.profile_check.replace('\'', r"'\''");
    format!("bash -lc '{check}'")
}

/// Whether every one of `packages` is installed.
#[must_use]
pub fn all_installed_script(packages: &[&str]) -> String {
    format!(
        "test \"$(dpkg-query -W -f='${{db:Status-Abbrev}}\\n' {} 2>/dev/null | grep -c '^ii')\" -eq {}",
        packages.join(" "),
        packages.len()
    )
}

/// The total size of the files in `--print-uris` output.
#[must_use]
pub fn parse_print_uris(output: &str) -> (usize, u64) {
    output
        .lines()
        .filter(|l| l.starts_with('\''))
        .filter_map(|l| l.split_whitespace().nth(2)?.parse::<u64>().ok())
        .fold((0, 0), |(n, total), size| (n + 1, total + size))
}

/// The first number in `output` (`du`, `grep -c`).
#[must_use]
pub fn parse_number(output: &str) -> Option<u64> {
    output.split_whitespace().next()?.parse().ok()
}

/// A known fix for a failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fix {
    /// What the user and the log see ("Using public name servers").
    pub label: &'static str,
    /// Run as root in the guest before the step is tried again. Empty:
    /// only try again.
    pub script: &'static str,
}

/// What a failed step's output says, and what to do about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Diagnosis {
    /// Try this, then the step again.
    Fix(Fix),
    /// No fix can help: stop and tell the user this.
    Stop(String),
    /// Nothing known: stop with the output.
    Unknown,
}

/// Reads a failed step's output (stdout and stderr together).
#[must_use]
pub fn diagnose(output: &str) -> Diagnosis {
    let has = |needle: &str| output.contains(needle);
    if has("No space left on device") || has("You don't have enough free space") {
        return Diagnosis::Stop(
            "The device is out of space. Free some up (the tools need about 1 GB), then retry."
                .to_owned(),
        );
    }
    if has("Temporary failure resolving") || has("Could not resolve") {
        return Diagnosis::Fix(Fix {
            label: "Using public name servers",
            script: "printf 'nameserver 1.1.1.1\\nnameserver 8.8.8.8\\nnameserver 9.9.9.9\\n' > /etc/resolv.conf",
        });
    }
    if has("dpkg was interrupted") {
        return Diagnosis::Fix(Fix {
            label: "Finishing an interrupted install",
            script: "DEBIAN_FRONTEND=noninteractive dpkg --configure -a",
        });
    }
    if has("Could not get lock") || has("Unable to acquire the dpkg frontend lock") {
        return Diagnosis::Fix(Fix {
            label: "Waiting for another install to finish",
            script: "sleep 15",
        });
    }
    if has("Hash Sum mismatch") || has("File has unexpected size") {
        return Diagnosis::Fix(Fix {
            label: "Downloading the damaged files again",
            script: "rm -rf /var/lib/apt/lists/partial/* /var/cache/apt/archives/partial/* && DEBIAN_FRONTEND=noninteractive apt-get -q update",
        });
    }
    if has("404  Not Found") || has("404 Not Found") || has("Unable to locate package") {
        return Diagnosis::Fix(Fix {
            label: "Updating the package lists",
            script: UPDATE_SCRIPT,
        });
    }
    if has("Unmet dependencies") || has("held broken packages") || has("apt --fix-broken") {
        return Diagnosis::Fix(Fix {
            label: "Repairing broken dependencies",
            script: "DEBIAN_FRONTEND=noninteractive apt-get -q -y -f install",
        });
    }
    if has("Network is unreachable")
        || has("Connection timed out")
        || has("Connection failed")
        || has("Failed to fetch")
    {
        return Diagnosis::Fix(Fix {
            label: "Waiting for the network",
            script: "sleep 20",
        });
    }
    Diagnosis::Unknown
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_plan_starts_with_the_system_and_ids_are_unique() {
        let plan = plan();
        assert_eq!(plan[0].kind, ItemKind::System);
        let ids: Vec<_> = plan.iter().map(|i| i.id).collect();
        assert_eq!(ids, ["system", "core", "c-cpp", "python", "java", "node"]);
        for item in &plan {
            assert!(!item.checks.is_empty(), "{}", item.id);
            assert!(
                item.id.chars().all(|c| c.is_ascii_lowercase() || c == '-'),
                "{}",
                item.id
            );
            for p in item.packages() {
                assert!(
                    p.chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "+-.".contains(c)),
                    "{p}"
                );
            }
        }
    }

    #[test]
    fn java_sets_java_home() {
        let java = plan()
            .into_iter()
            .find(|i| i.id == "java")
            .unwrap_or_else(|| unreachable!());
        let script = configure_script(&java);
        assert!(script.contains("/etc/profile.d/pocketdev-java.sh"));
        assert!(script.contains("export JAVA_HOME="));
        assert!(script.contains(">> /etc/bash.bashrc"));
        assert!(script.contains(">> /etc/profile"));
        assert!(script.contains(SOURCE_LINE));
        assert_eq!(
            verify_configure_script(&java),
            "bash -lc 'test -x \"$JAVA_HOME/bin/javac\"'"
        );
        assert_eq!(
            all_installed_script(&["gcc", "make"]),
            "test \"$(dpkg-query -W -f='${db:Status-Abbrev}\\n' gcc make 2>/dev/null | grep -c '^ii')\" -eq 2"
        );
    }

    #[test]
    fn apt_commands_never_ask() {
        for s in [
            download_script(&["gcc"]),
            install_script(&["gcc"]),
            print_uris_script(&["gcc"]),
        ] {
            assert!(
                s.starts_with("DEBIAN_FRONTEND=noninteractive apt-get -q -y"),
                "{s}"
            );
        }
        assert!(download_script(&["a", "b"]).ends_with("--download-only a b"));
    }

    #[test]
    fn print_uris_sums_the_sizes() {
        let out = "'http://ports.ubuntu.com/pool/main/g/gcc.deb' gcc_13_arm64.deb 1000 SHA256:ab\n\
                   'http://ports.ubuntu.com/pool/main/m/make.deb' make_4_arm64.deb 2500 SHA256:cd\n\
                   W: something else\n";
        assert_eq!(parse_print_uris(out), (2, 3500));
        assert_eq!(parse_print_uris(""), (0, 0));
        assert_eq!(
            parse_number("12345\t/var/cache/apt/archives\n"),
            Some(12345)
        );
        assert_eq!(parse_number(""), None);
    }

    #[test]
    fn known_failures_have_fixes() {
        let fix = |out: &str| match diagnose(out) {
            Diagnosis::Fix(f) => f.label,
            other => panic!("{other:?}"),
        };
        assert_eq!(
            fix(
                "W: Failed to fetch http://ports.ubuntu.com/  Temporary failure resolving 'ports.ubuntu.com'"
            ),
            "Using public name servers"
        );
        assert_eq!(
            fix("E: dpkg was interrupted, you must manually run 'dpkg --configure -a'"),
            "Finishing an interrupted install"
        );
        assert_eq!(
            fix("E: Could not get lock /var/lib/dpkg/lock-frontend"),
            "Waiting for another install to finish"
        );
        assert_eq!(
            fix("E: Failed to fetch x  404  Not Found [IP: 1.2.3.4 80]"),
            "Updating the package lists"
        );
        assert_eq!(
            fix("E: Unmet dependencies. Try 'apt --fix-broken install'"),
            "Repairing broken dependencies"
        );
        assert_eq!(
            fix("Hash Sum mismatch"),
            "Downloading the damaged files again"
        );
        assert_eq!(
            fix("Could not connect: Network is unreachable"),
            "Waiting for the network"
        );
        assert!(matches!(
            diagnose("dpkg: error: No space left on device"),
            Diagnosis::Stop(_)
        ));
        assert_eq!(diagnose("segmentation fault"), Diagnosis::Unknown);
    }

    #[test]
    fn steps_are_numbered_in_order() {
        assert_eq!(StepKind::Download.number(), 1);
        assert_eq!(StepKind::VerifyConfigure.number(), 6);
    }
}
