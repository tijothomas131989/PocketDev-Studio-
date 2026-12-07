//! What to install.

use std::fmt;

/// Longest [`EnvId`].
const MAX_ID: usize = 64;

/// Why a request cannot be installed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum InvalidRequest {
    #[error("an environment id is 1 to 64 of a-z, 0-9 and '-', not starting with '-': {0:?}")]
    Id(String),
    #[error("a SHA-256 digest is 64 hex digits: {0:?}")]
    Digest(String),
    #[error("only https:// downloads are allowed (http:// only for this device): {0:?}")]
    Url(String),
    #[error("a name is 1 to 80 printable characters")]
    Name,
    #[error("a single file's name must be one plain path component: {0:?}")]
    FileName(String),
    #[error("the artifact's size ({size} bytes) exceeds the limit ({limit} bytes)")]
    TooLarge { size: u64, limit: u64 },
    #[error(
        "a guest file needs a safe relative path, at most {MAX_GUEST_FILE} bytes and a mode up to 0o777: {0:?}"
    )]
    GuestFile(String),
    #[error("at most {MAX_GUEST_FILES} guest files")]
    TooManyGuestFiles,
}

/// Largest [`GuestFile`].
pub const MAX_GUEST_FILE: usize = 64 << 10;
/// Most [`GuestFile`]s in one request.
pub const MAX_GUEST_FILES: usize = 32;

/// Identifies an installed environment (`ubuntu-24.04`, `node-22`). Safe as
/// a directory name on every platform: lowercase ASCII letters, digits and
/// `-`, at most 64, not starting with `-`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize)]
#[serde(transparent)]
pub struct EnvId(String);

impl EnvId {
    /// # Errors
    /// When `id` is not a safe identifier.
    pub fn new(id: &str) -> Result<Self, InvalidRequest> {
        let ok = !id.is_empty()
            && id.len() <= MAX_ID
            && !id.starts_with('-')
            && id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        if ok {
            Ok(Self(id.to_owned()))
        } else {
            Err(InvalidRequest::Id(id.chars().take(MAX_ID + 1).collect()))
        }
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl<'de> serde::Deserialize<'de> for EnvId {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Self::new(&s).map_err(serde::de::Error::custom)
    }
}

impl fmt::Display for EnvId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A SHA-256 digest, as 32 bytes. Printed as lowercase hex.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Sha256([u8; 32]);

impl Sha256 {
    #[must_use]
    pub const fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// Parses 64 hex digits, either case.
    ///
    /// # Errors
    /// When `text` is not exactly 64 hex digits.
    pub fn from_hex(text: &str) -> Result<Self, InvalidRequest> {
        let bad = || InvalidRequest::Digest(text.chars().take(70).collect());
        let b = text.as_bytes();
        if b.len() != 64 {
            return Err(bad());
        }
        let nibble = |c: u8| match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'a'..=b'f' => Some(c - b'a' + 10),
            b'A'..=b'F' => Some(c - b'A' + 10),
            _ => None,
        };
        let mut out = [0u8; 32];
        for (i, pair) in b.chunks_exact(2).enumerate() {
            out[i] = (nibble(pair[0]).ok_or_else(bad)? << 4) | nibble(pair[1]).ok_or_else(bad)?;
        }
        Ok(Self(out))
    }

    #[must_use]
    pub fn to_hex(&self) -> String {
        use fmt::Write as _;
        let mut s = String::with_capacity(64);
        for b in self.0 {
            let _ = write!(s, "{b:02x}");
        }
        s
    }

    /// The first 12 hex digits, for file names and logs.
    #[must_use]
    pub fn short(&self) -> String {
        self.to_hex()[..12].to_owned()
    }
}

impl fmt::Debug for Sha256 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Sha256({})", self.to_hex())
    }
}

impl fmt::Display for Sha256 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

impl serde::Serialize for Sha256 {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_hex())
    }
}

impl<'de> serde::Deserialize<'de> for Sha256 {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Self::from_hex(&s).map_err(serde::de::Error::custom)
    }
}

/// How the downloaded bytes become files.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArchiveFormat {
    /// A gzip-compressed tar archive (`.tar.gz`, `.tgz`, `.crate`).
    TarGz,
    /// An uncompressed tar archive.
    Tar,
    /// A single file, kept as it is under `name` (one path component).
    File { name: String },
}

/// Bounds on what an archive may unpack to, so a hostile or broken archive
/// cannot fill the device ("zip bomb").
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Limits {
    /// Largest download.
    pub max_download: u64,
    /// Most bytes unpacked.
    pub max_unpacked: u64,
    /// Most archive entries.
    pub max_entries: u64,
}

impl Default for Limits {
    /// Room for a full Ubuntu root filesystem (about 30 MB compressed and
    /// 80 MB unpacked for ubuntu-base, much more once packages are added).
    fn default() -> Self {
        Self {
            max_download: 2 << 30,
            max_unpacked: 8 << 30,
            max_entries: 1_000_000,
        }
    }
}

/// A downloadable artifact.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Artifact {
    pub url: String,
    pub sha256: Sha256,
    /// Expected size in bytes, when known: a download that grows past it
    /// stops early instead of after gigabytes.
    pub size: Option<u64>,
    pub format: ArchiveFormat,
    /// Leading path components dropped from every entry (`tar
    /// --strip-components`), for archives that wrap everything in one
    /// top-level folder.
    #[serde(default)]
    pub strip_components: u32,
}

/// Is `url` acceptable? `https://` anywhere; `http://` only to this device
/// (tests, and a developer's local mirror).
fn url_ok(url: &str) -> bool {
    if url.len() > 2048 || url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return false;
    }
    if let Some(rest) = url.strip_prefix("https://") {
        return !rest.is_empty() && !rest.starts_with('/');
    }
    url.strip_prefix("http://").is_some_and(|rest| {
        let host = rest.split(['/', '?', '#']).next().unwrap_or("");
        let host = host.rsplit_once(':').map_or(host, |(h, _)| h);
        matches!(host, "127.0.0.1" | "localhost" | "[::1]")
    })
}

/// A small file the installer writes into the environment after unpacking
/// it, before the environment is published: configuration the archive
/// lacks (a root file system's `/etc/resolv.conf`, say). It replaces what
/// the archive put at that path; a link there is replaced, never written
/// through.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GuestFile {
    /// Relative to the environment's root (`etc/resolv.conf`).
    pub path: String,
    pub contents: String,
    /// Unix permission bits (`0o644`); ignored where there are none.
    #[serde(default = "GuestFile::default_mode")]
    pub mode: u32,
}

impl GuestFile {
    const fn default_mode() -> u32 {
        0o644
    }

    /// A file with the default mode, `0o644`.
    #[must_use]
    pub fn new(path: &str, contents: &str) -> Self {
        Self {
            path: path.into(),
            contents: contents.into(),
            mode: Self::default_mode(),
        }
    }

    /// The path, checked like an archive entry's.
    ///
    /// # Errors
    /// The path is empty, absolute, or leaves the root.
    pub fn rel_path(&self) -> Result<crate::RelPath, InvalidRequest> {
        crate::archive_path(&self.path, 0)
            .ok()
            .flatten()
            .ok_or_else(|| InvalidRequest::GuestFile(self.path.chars().take(80).collect()))
    }
}

/// Everything needed to install one environment.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct InstallRequest {
    pub id: EnvId,
    /// Shown to the user (`Ubuntu 24.04 base`).
    pub name: String,
    pub version: String,
    pub artifact: Artifact,
    #[serde(default)]
    pub limits: Limits,
    /// Written into the environment after unpacking.
    #[serde(default)]
    pub files: Vec<GuestFile>,
}

impl InstallRequest {
    /// Checks everything that can be checked before downloading.
    ///
    /// # Errors
    /// The first problem found.
    pub fn validate(&self) -> Result<(), InvalidRequest> {
        let printable = |s: &str| {
            !s.trim().is_empty() && s.chars().count() <= 80 && !s.chars().any(char::is_control)
        };
        if !printable(&self.name) || !printable(&self.version) {
            return Err(InvalidRequest::Name);
        }
        if !url_ok(&self.artifact.url) {
            return Err(InvalidRequest::Url(
                self.artifact.url.chars().take(120).collect(),
            ));
        }
        if let ArchiveFormat::File { name } = &self.artifact.format {
            let one = crate::archive_path(name, 0)
                .ok()
                .flatten()
                .is_some_and(|p| p.components().count() == 1);
            if !one {
                return Err(InvalidRequest::FileName(name.chars().take(80).collect()));
            }
        }
        if self.files.len() > MAX_GUEST_FILES {
            return Err(InvalidRequest::TooManyGuestFiles);
        }
        for file in &self.files {
            file.rel_path()?;
            if file.contents.len() > MAX_GUEST_FILE || file.mode > 0o777 {
                return Err(InvalidRequest::GuestFile(
                    file.path.chars().take(80).collect(),
                ));
            }
        }
        if let Some(size) = self.artifact.size
            && size > self.limits.max_download
        {
            return Err(InvalidRequest::TooLarge {
                size,
                limit: self.limits.max_download,
            });
        }
        Ok(())
    }

    /// The download's size limit: the expected size when known, else the
    /// general limit.
    #[must_use]
    pub fn download_limit(&self) -> u64 {
        self.artifact.size.map_or(self.limits.max_download, |s| {
            s.min(self.limits.max_download)
        })
    }
}
