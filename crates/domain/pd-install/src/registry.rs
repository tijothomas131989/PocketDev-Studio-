//! What is installed.
//!
//! One [`EnvRecord`] per environment, kept by the application in its
//! encrypted store, and which of them is the **default** (Stage 8: where new
//! terminals open and the Runtime Manager looks). Stored as versioned text,
//! one tab-separated line per record: readable when debugging, and a
//! damaged line costs one record, not the registry.
//!
//! Format 2 (Stage 8) adds a `default` line and, per record, when its
//! developer tools were set up. Format 1 is still read.

use std::fmt::Write as _;

use pd_core::Timestamp;

use crate::{EnvId, Sha256};

/// Version of the stored form; [`EnvRegistry::decode`] refuses newer ones.
pub const REGISTRY_FORMAT: u32 = 2;

const HEADER: &str = "pocketdev-env-registry";
/// Starts the line naming the default environment (format 2).
const DEFAULT_LINE: &str = "default\t";

/// Why a stored registry cannot be read at all.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RegistryError {
    #[error("the environment registry was written by a newer version (format {0})")]
    NewerFormat(u32),
    #[error("this is not an environment registry")]
    NotARegistry,
}

/// One installed environment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvRecord {
    pub id: EnvId,
    pub name: String,
    pub version: String,
    /// Where it is (an absolute path on this device).
    pub path: String,
    /// Where it came from, and the digest it was checked against.
    pub url: String,
    pub sha256: Sha256,
    pub download_bytes: u64,
    pub unpacked_bytes: u64,
    pub installed_at: Timestamp,
    /// When its developer tools (the Linux foundation) were last set up.
    pub tools_at: Option<Timestamp>,
}

/// The installed environments, ordered by id, and the default one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EnvRegistry {
    records: Vec<EnvRecord>,
    /// Always one of `records`.
    default: Option<EnvId>,
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c => out.push(c),
        }
    }
    out
}

fn unescape(s: &str) -> Option<String> {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            out.push(match chars.next()? {
                '\\' => '\\',
                't' => '\t',
                'n' => '\n',
                'r' => '\r',
                _ => return None,
            });
        } else {
            out.push(c);
        }
    }
    Some(out)
}

impl EnvRegistry {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// In id order.
    pub fn iter(&self) -> impl Iterator<Item = &EnvRecord> {
        self.records.iter()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.records.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    #[must_use]
    pub fn get(&self, id: &EnvId) -> Option<&EnvRecord> {
        self.records.iter().find(|r| &r.id == id)
    }

    /// Adds or replaces the record with this id; returns the one replaced.
    pub fn upsert(&mut self, record: EnvRecord) -> Option<EnvRecord> {
        match self.records.binary_search_by(|r| r.id.cmp(&record.id)) {
            Ok(i) => Some(std::mem::replace(&mut self.records[i], record)),
            Err(i) => {
                self.records.insert(i, record);
                None
            }
        }
    }

    /// Removes the record; the default too, when it was this one.
    pub fn remove(&mut self, id: &EnvId) -> Option<EnvRecord> {
        let i = self.records.iter().position(|r| &r.id == id)?;
        if self.default.as_ref() == Some(id) {
            self.default = None;
        }
        Some(self.records.remove(i))
    }

    /// The environment new terminals open in, if not the device's own.
    #[must_use]
    pub const fn default_id(&self) -> Option<&EnvId> {
        self.default.as_ref()
    }

    /// Makes `id` the default (`None`: the device's own). Returns false,
    /// changing nothing, when `id` is not installed.
    pub fn set_default(&mut self, id: Option<EnvId>) -> bool {
        if let Some(id) = &id
            && self.get(id).is_none()
        {
            return false;
        }
        self.default = id;
        true
    }

    /// The stored form.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut o = format!("{HEADER} {REGISTRY_FORMAT}\n");
        if let Some(id) = &self.default {
            let _ = writeln!(o, "{DEFAULT_LINE}{id}");
        }
        for r in &self.records {
            let _ = writeln!(
                o,
                "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                r.id,
                escape(&r.name),
                escape(&r.version),
                escape(&r.path),
                escape(&r.url),
                r.sha256,
                r.download_bytes,
                r.unpacked_bytes,
                r.installed_at.as_unix_millis(),
                r.tools_at
                    .map_or_else(String::new, |t| t.as_unix_millis().to_string())
            );
        }
        o.into_bytes()
    }

    /// Reads the stored form. Returns the registry and how many lines were
    /// damaged and skipped.
    ///
    /// # Errors
    /// When the bytes are not a registry, or come from a newer format.
    pub fn decode(bytes: &[u8]) -> Result<(Self, usize), RegistryError> {
        let text = String::from_utf8_lossy(bytes);
        let mut lines = text.lines();
        let format: u32 = lines
            .next()
            .and_then(|h| h.strip_prefix(HEADER))
            .and_then(|v| v.trim().parse().ok())
            .ok_or(RegistryError::NotARegistry)?;
        if format > REGISTRY_FORMAT {
            return Err(RegistryError::NewerFormat(format));
        }
        let mut registry = Self::new();
        let mut skipped = 0;
        let mut default = None;
        for line in lines.filter(|l| !l.is_empty()) {
            if let Some(id) = line.strip_prefix(DEFAULT_LINE) {
                match EnvId::new(id) {
                    Ok(id) => default = Some(id),
                    Err(_) => skipped += 1,
                }
                continue;
            }
            let parse = || -> Option<EnvRecord> {
                let f: Vec<&str> = line.split('\t').collect();
                // Format 1 has no set-up time.
                let (fields, tools) = match f.len() {
                    9 => (&f[..], ""),
                    10 => (&f[..9], f[9]),
                    _ => return None,
                };
                let [id, name, version, path, url, sha, down, unpacked, at] = fields[..] else {
                    return None;
                };
                let tools_at = if tools.is_empty() {
                    None
                } else {
                    Some(Timestamp::from_unix_millis(tools.parse().ok()?))
                };
                Some(EnvRecord {
                    id: EnvId::new(id).ok()?,
                    name: unescape(name)?,
                    version: unescape(version)?,
                    path: unescape(path)?,
                    url: unescape(url)?,
                    sha256: Sha256::from_hex(sha).ok()?,
                    download_bytes: down.parse().ok()?,
                    unpacked_bytes: unpacked.parse().ok()?,
                    installed_at: Timestamp::from_unix_millis(at.parse().ok()?),
                    tools_at,
                })
            };
            match parse() {
                Some(r) => {
                    registry.upsert(r);
                }
                None => skipped += 1,
            }
        }
        // A default whose record was damaged (or removed) is dropped.
        if let Some(id) = default
            && !registry.set_default(Some(id))
        {
            skipped += 1;
        }
        Ok((registry, skipped))
    }
}
