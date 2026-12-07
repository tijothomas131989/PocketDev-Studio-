//! Where an archive entry may go.
//!
//! An archive names its entries with `/`-separated paths it chooses itself.
//! A hostile or broken one can name `../../.bashrc`, `/etc/passwd` or
//! `C:\Windows\…`. [`archive_path`] accepts only paths that stay inside the
//! destination, written in a form every platform reads the same way.
//!
//! Symbolic links are the other way out: an entry `lib -> /` followed by
//! `lib/etc/passwd` would write outside. That is the extractor's job to
//! stop (it never writes through a link it created), because only it knows
//! which entries became links.

use std::fmt;

/// Why an entry path was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum UnsafePath {
    #[error("absolute path {0:?}")]
    Absolute(String),
    #[error("path {0:?} leaves the destination (..)")]
    ParentDir(String),
    #[error("path {0:?} holds NUL, a backslash or a drive letter")]
    Character(String),
    #[error("path {0:?} cannot be written on Windows (reserved name or character)")]
    NotOnWindows(String),
    #[error("path {0:?} is too long")]
    TooLong(String),
}

/// Longest accepted entry path, in bytes (Linux's `PATH_MAX`).
pub const MAX_PATH: usize = 4096;

/// A relative path inside the destination: non-empty `/`-separated
/// components, none of them `.`, `..` or empty.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RelPath(String);

impl RelPath {
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The components, outermost first.
    pub fn components(&self) -> impl Iterator<Item = &str> {
        self.0.split('/')
    }
}

impl fmt::Display for RelPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

fn shorten(raw: &str) -> String {
    raw.chars().take(200).collect()
}

/// Where the entry named `raw` goes, after dropping `strip` leading
/// components. `Ok(None)`: nothing to write (the archive's root, `./`, or a
/// path entirely stripped away).
///
/// `.` components and repeated or trailing `/` are dropped; `..` anywhere is
/// refused (even `a/../b`, which stays inside: no honest archive needs it).
///
/// # Errors
/// When the path is absolute, climbs out, or holds a character that means
/// something else on another platform (`\` and `:` on Windows, NUL).
pub fn archive_path(raw: &str, strip: u32) -> Result<Option<RelPath>, UnsafePath> {
    if raw.len() > MAX_PATH {
        return Err(UnsafePath::TooLong(shorten(raw)));
    }
    if raw.starts_with('/') {
        return Err(UnsafePath::Absolute(shorten(raw)));
    }
    // `C:/…`, `\\server\…` and `a\..\..\b` look harmless on Unix and are
    // not on Windows. (A `:` elsewhere is fine on Unix: `File::Spec.3pm`.)
    let drive = raw.as_bytes().get(1) == Some(&b':') && raw.as_bytes()[0].is_ascii_alphabetic();
    if drive || raw.contains(['\0', '\\']) {
        return Err(UnsafePath::Character(shorten(raw)));
    }
    let mut parts = Vec::new();
    for c in raw.split('/') {
        match c {
            "" | "." => {}
            ".." => return Err(UnsafePath::ParentDir(shorten(raw))),
            c => parts.push(c),
        }
    }
    let strip = usize::try_from(strip).unwrap_or(usize::MAX);
    if parts.len() <= strip {
        return Ok(None);
    }
    Ok(Some(RelPath(parts[strip..].join("/"))))
}

/// Can `path` be written on Windows as named? Refuses `:` (alternate data
/// streams), the characters Windows forbids, names ending in `.` or space,
/// and device names (`CON`, `NUL`, `COM1`, `aux.txt`, …), which open a
/// device instead of a file.
///
/// # Errors
/// [`UnsafePath::NotOnWindows`].
pub fn windows_safe(path: &RelPath) -> Result<(), UnsafePath> {
    const DEVICES: &[&str] = &[
        "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
        "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
    ];
    for c in path.components() {
        let stem = c
            .split('.')
            .next()
            .unwrap_or(c)
            .trim_end()
            .to_ascii_lowercase();
        let bad = c.contains([':', '<', '>', '"', '|', '?', '*'])
            || c.chars().any(|ch| u32::from(ch) < 32)
            || c.ends_with(['.', ' '])
            || DEVICES.contains(&stem.as_str());
        if bad {
            return Err(UnsafePath::NotOnWindows(shorten(path.as_str())));
        }
    }
    Ok(())
}
