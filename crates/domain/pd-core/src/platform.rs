//! Target platforms and the Platform Capability Honesty Matrix.
//!
//! The Constitution requires PocketDev Studio never to claim a capability a
//! platform cannot deliver. The matrix in `docs/FOUNDATION_PLAN.md` §2.6 is
//! encoded here as data, so the UI, diagnostics and AI agents all read one
//! source of truth instead of making their own assumptions.

use std::fmt;

/// An operating environment PocketDev Studio ships on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Platform {
    Windows,
    MacOs,
    Linux,
    Android,
    Ios,
    Web,
}

/// A user-visible capability whose availability differs by platform.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    /// Encrypted local database.
    EncryptedLocalStorage,
    /// A shell or PTY running on this device.
    LocalTerminal,
    /// Compilers and SDKs running on this device.
    LocalToolchains,
    /// On-device LLM inference.
    LocalAiInference,
    /// SSH client connections.
    Ssh,
    /// Android Debug Bridge to physical devices.
    Adb,
}

/// How a capability is delivered on a platform.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Support {
    /// Runs natively on this device.
    Native,
    /// Runs on this device inside a compatibility layer (PRoot on Android).
    Emulated,
    /// Available only through a remote host (SSH or a cloud runner).
    Remote,
    /// Not available on this platform.
    Unavailable,
}

impl Platform {
    /// Every platform, for exhaustive tests and settings screens.
    pub const ALL: [Self; 6] = [
        Self::Windows,
        Self::MacOs,
        Self::Linux,
        Self::Android,
        Self::Ios,
        Self::Web,
    ];

    /// The platform this binary was compiled for.
    #[must_use]
    pub const fn current() -> Self {
        if cfg!(target_arch = "wasm32") {
            Self::Web
        } else if cfg!(target_os = "android") {
            Self::Android
        } else if cfg!(target_os = "ios") {
            Self::Ios
        } else if cfg!(target_os = "macos") {
            Self::MacOs
        } else if cfg!(target_os = "windows") {
            Self::Windows
        } else {
            Self::Linux
        }
    }

    /// Display name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Windows => "Windows",
            Self::MacOs => "macOS",
            Self::Linux => "Linux",
            Self::Android => "Android",
            Self::Ios => "iOS / iPadOS",
            Self::Web => "Web",
        }
    }

    /// Whether the primary input is touch (drives 48 px minimum targets).
    #[must_use]
    pub const fn is_touch_first(self) -> bool {
        matches!(self, Self::Android | Self::Ios)
    }

    /// The honesty matrix: how `capability` is delivered on this platform.
    #[must_use]
    // One arm per platform policy keeps the matrix reviewable, even where
    // two platforms happen to share an outcome.
    #[allow(clippy::match_same_arms)]
    pub const fn support(self, capability: Capability) -> Support {
        use Capability as C;
        use Support::{Emulated, Native, Remote, Unavailable};
        match (self, capability) {
            // Desktop: everything runs natively.
            (Self::Windows | Self::MacOs | Self::Linux, _) => Native,

            // Android: native shell; toolchains via PRoot + Ubuntu ARM64.
            (Self::Android, C::LocalToolchains) => Emulated,
            (Self::Android, _) => Native,

            // iOS: no fork/exec and no downloaded executables (App Store 2.5.2).
            (Self::Ios, C::LocalTerminal | C::LocalToolchains | C::Adb) => Remote,
            (Self::Ios, C::EncryptedLocalStorage | C::LocalAiInference | C::Ssh) => Native,

            // Web: browser sandbox, so no processes and no raw TCP.
            (Self::Web, C::EncryptedLocalStorage) => Native,
            (Self::Web, C::LocalTerminal | C::LocalToolchains | C::Ssh) => Remote,
            (Self::Web, C::LocalAiInference | C::Adb) => Unavailable,
        }
    }
}

impl Capability {
    /// Every capability.
    pub const ALL: [Self; 6] = [
        Self::EncryptedLocalStorage,
        Self::LocalTerminal,
        Self::LocalToolchains,
        Self::LocalAiInference,
        Self::Ssh,
        Self::Adb,
    ];

    /// Display name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::EncryptedLocalStorage => "Encrypted storage",
            Self::LocalTerminal => "Terminal",
            Self::LocalToolchains => "Toolchains",
            Self::LocalAiInference => "Local AI",
            Self::Ssh => "SSH",
            Self::Adb => "ADB",
        }
    }
}

impl Support {
    /// Short label for status chips.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Native => "On device",
            Self::Emulated => "On device (PRoot)",
            Self::Remote => "Remote",
            Self::Unavailable => "Not available",
        }
    }
}

impl fmt::Display for Platform {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ios_never_claims_local_execution() {
        // App Store guideline 2.5.2: no local compilers or shells on iOS.
        assert_eq!(
            Platform::Ios.support(Capability::LocalTerminal),
            Support::Remote
        );
        assert_eq!(
            Platform::Ios.support(Capability::LocalToolchains),
            Support::Remote
        );
    }

    #[test]
    fn web_never_claims_processes_or_raw_sockets() {
        for c in [
            Capability::LocalTerminal,
            Capability::LocalToolchains,
            Capability::Ssh,
        ] {
            assert_ne!(Platform::Web.support(c), Support::Native, "{c:?}");
        }
        assert_eq!(Platform::Web.support(Capability::Adb), Support::Unavailable);
    }

    #[test]
    fn android_toolchains_run_under_proot() {
        assert_eq!(
            Platform::Android.support(Capability::LocalToolchains),
            Support::Emulated
        );
        assert_eq!(
            Platform::Android.support(Capability::LocalTerminal),
            Support::Native
        );
    }

    #[test]
    fn every_platform_stores_data_locally_and_encrypted() {
        for p in Platform::ALL {
            assert_eq!(
                p.support(Capability::EncryptedLocalStorage),
                Support::Native,
                "{p}"
            );
        }
    }

    #[test]
    fn emulation_exists_only_on_android() {
        for p in Platform::ALL {
            for c in Capability::ALL {
                if p.support(c) == Support::Emulated {
                    assert_eq!(p, Platform::Android, "{p} {c:?}");
                }
            }
        }
    }

    #[test]
    fn current_platform_matches_build_target() {
        let p = Platform::current();
        if cfg!(target_os = "linux") && !cfg!(target_os = "android") {
            assert_eq!(p, Platform::Linux);
        }
        assert!(Platform::ALL.contains(&p));
    }

    #[test]
    fn touch_first_only_on_mobile() {
        let touch: Vec<_> = Platform::ALL
            .into_iter()
            .filter(|p| p.is_touch_first())
            .collect();
        assert_eq!(touch, vec![Platform::Android, Platform::Ios]);
    }
}
