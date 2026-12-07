//! The environments PocketDev offers to install (Stage 5).
//!
//! Each entry is pinned: an exact release, its SHA-256 digest from the
//! publisher's own checksum list, and its size. Moving to a newer release is
//! a reviewed code change, never something a server decides.

use crate::{ArchiveFormat, Artifact, EnvId, GuestFile, InstallRequest, Limits, Sha256};

/// A processor architecture a Linux root file system is built for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Arch {
    X86_64,
    Aarch64,
}

impl Arch {
    /// The architecture this program was built for, when root file systems
    /// exist for it.
    #[must_use]
    pub const fn this_device() -> Option<Self> {
        if cfg!(target_arch = "x86_64") {
            Some(Self::X86_64)
        } else if cfg!(target_arch = "aarch64") {
            Some(Self::Aarch64)
        } else {
            None
        }
    }

    /// Debian's and Ubuntu's name for it.
    #[must_use]
    pub const fn debian_name(self) -> &'static str {
        match self {
            Self::X86_64 => "amd64",
            Self::Aarch64 => "arm64",
        }
    }
}

/// The id Ubuntu LTS is installed under.
pub const UBUNTU_ID: &str = "ubuntu-24-04";

/// Ubuntu 24.04.5 LTS base, from
/// `https://cdimage.ubuntu.com/ubuntu-base/releases/24.04/release/`; the
/// digests are those of that folder's `SHA256SUMS`.
const UBUNTU_VERSION: &str = "24.04.5";
const UBUNTU_BASE: &str = "https://cdimage.ubuntu.com/ubuntu-base/releases/24.04/release";
const UBUNTU_AMD64: (&str, u64) = (
    "e77b6f10c2590cef872b33ee9f635a0e3fd1f57fb074c0e52b5c7f56147a0c86",
    30_028_293,
);
const UBUNTU_ARM64: (&str, u64) = (
    "a91d5a93010193712d346d761372b7c9db6dfcf093893161c64ca107f05914f2",
    29_936_675,
);

/// Name servers for guests. A root file system has no resolver of its own
/// and Android has no `/etc/resolv.conf` to share, so without this the
/// guest cannot resolve any name (`apt-get update` fails).
pub const GUEST_RESOLV_CONF: &str = "\
# Written by PocketDev when this environment was installed.
nameserver 1.1.1.1
nameserver 8.8.8.8
";

/// The guest's `/etc/hosts`: `localhost` on both loopback addresses.
pub const GUEST_HOSTS: &str = "\
# Written by PocketDev when this environment was installed.
127.0.0.1 localhost
::1 localhost ip6-localhost ip6-loopback
";

/// Files every Linux guest gets on top of its archive.
fn guest_files() -> Vec<GuestFile> {
    vec![
        GuestFile::new("etc/resolv.conf", GUEST_RESOLV_CONF),
        GuestFile::new("etc/hosts", GUEST_HOSTS),
    ]
}

/// Ubuntu LTS for `arch`.
///
/// # Panics
/// Never: the pinned values are checked by this crate's tests.
#[must_use]
#[allow(clippy::expect_used)]
pub fn ubuntu(arch: Arch) -> InstallRequest {
    let (digest, size) = match arch {
        Arch::X86_64 => UBUNTU_AMD64,
        Arch::Aarch64 => UBUNTU_ARM64,
    };
    InstallRequest {
        id: EnvId::new(UBUNTU_ID).expect("a valid id"),
        name: "Ubuntu 24.04 LTS".into(),
        version: UBUNTU_VERSION.into(),
        artifact: Artifact {
            url: format!(
                "{UBUNTU_BASE}/ubuntu-base-{UBUNTU_VERSION}-base-{}.tar.gz",
                arch.debian_name()
            ),
            sha256: Sha256::from_hex(digest).expect("a valid digest"),
            size: Some(size),
            format: ArchiveFormat::TarGz,
            strip_components: 0,
        },
        limits: Limits::default(),
        files: guest_files(),
    }
}

/// Everything offered for `arch`, in the order shown.
#[must_use]
pub fn catalogue(arch: Arch) -> Vec<InstallRequest> {
    vec![ubuntu(arch)]
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn every_entry_is_valid_and_pinned() {
        for arch in [Arch::X86_64, Arch::Aarch64] {
            for entry in catalogue(arch) {
                entry.validate().unwrap();
                assert!(entry.artifact.url.starts_with("https://"));
                assert!(entry.artifact.url.contains(arch.debian_name()));
                assert!(entry.artifact.size.is_some());
                let paths: Vec<_> = entry.files.iter().map(|f| f.path.as_str()).collect();
                assert_eq!(paths, ["etc/resolv.conf", "etc/hosts"]);
            }
        }
        assert_ne!(
            ubuntu(Arch::X86_64).artifact.sha256,
            ubuntu(Arch::Aarch64).artifact.sha256
        );
    }

    #[test]
    fn guests_get_name_servers() {
        let servers: Vec<_> = GUEST_RESOLV_CONF
            .lines()
            .filter_map(|l| l.strip_prefix("nameserver "))
            .collect();
        assert_eq!(servers, ["1.1.1.1", "8.8.8.8"]);
    }
}
