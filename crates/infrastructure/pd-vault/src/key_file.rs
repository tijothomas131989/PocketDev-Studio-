//! The wrapped database key on disk.
//!
//! Format (version 1):
//! `b"PDWK"` ‖ `1` ‖ backend name length (1 byte) ‖ backend name (UTF-8) ‖
//! wrapped key. The backend name is not secret; it lets an error say which
//! key store a file needs (for example a file copied from another device).

use std::io::Write as _;
use std::path::{Path, PathBuf};

use pd_crypto::{AeadKey, KEY_LEN};
use pd_ports::{VaultError, VaultPort};

/// File name of the wrapped database key.
pub const KEY_FILE: &str = "pocketdev.key";

const MAGIC: &[u8; 4] = b"PDWK";
const FORMAT_V1: u8 = 1;

/// Why the database key could not be produced.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum KeyFileError {
    /// Data exists but its key file does not. Making a new key would not
    /// open the data, so this is reported instead.
    #[error("the database key file {0} is missing, but encrypted data exists")]
    Missing(PathBuf),
    #[error("the database key file is damaged: {0}")]
    Damaged(String),
    #[error("the database key was wrapped by {found}, but this device uses {expected}")]
    WrongBackend { found: String, expected: String },
    #[error(transparent)]
    Vault(#[from] VaultError),
    #[error("cannot write the database key file: {0}")]
    Io(String),
}

fn encode(backend: &str, wrapped: &[u8]) -> Result<Vec<u8>, KeyFileError> {
    let name = backend.as_bytes();
    let len =
        u8::try_from(name.len()).map_err(|_| KeyFileError::Io("backend name too long".into()))?;
    let mut out = Vec::with_capacity(6 + name.len() + wrapped.len());
    out.extend_from_slice(MAGIC);
    out.push(FORMAT_V1);
    out.push(len);
    out.extend_from_slice(name);
    out.extend_from_slice(wrapped);
    Ok(out)
}

fn decode(bytes: &[u8]) -> Result<(&str, &[u8]), KeyFileError> {
    let damaged = |why: &str| KeyFileError::Damaged(why.to_string());
    let rest = bytes
        .strip_prefix(MAGIC)
        .ok_or_else(|| damaged("not a PocketDev key file"))?;
    let (&version, rest) = rest.split_first().ok_or_else(|| damaged("truncated"))?;
    if version != FORMAT_V1 {
        return Err(damaged(&format!("unknown format version {version}")));
    }
    let (&len, rest) = rest.split_first().ok_or_else(|| damaged("truncated"))?;
    if rest.len() < usize::from(len) {
        return Err(damaged("truncated"));
    }
    let (name, wrapped) = rest.split_at(usize::from(len));
    let name = std::str::from_utf8(name).map_err(|_| damaged("bad backend name"))?;
    if wrapped.is_empty() {
        return Err(damaged("no wrapped key"));
    }
    Ok((name, wrapped))
}

fn unwrap_key(vault: &dyn VaultPort, purpose: &str, bytes: &[u8]) -> Result<AeadKey, KeyFileError> {
    let (backend, wrapped) = decode(bytes)?;
    let expected = vault.info().backend;
    if backend != expected {
        return Err(KeyFileError::WrongBackend {
            found: backend.to_string(),
            expected: expected.to_string(),
        });
    }
    let key = vault.unwrap(purpose, wrapped)?;
    AeadKey::from_slice(&key)
        .map_err(|_| KeyFileError::Damaged(format!("unwrapped key is not {KEY_LEN} bytes")))
}

/// Writes `bytes` to `path` so that a crash leaves either the old file or
/// the complete new one: temporary file, flush to disk, rename.
fn write_atomically(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("key.tmp");
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)?;
    // Make the rename itself durable (directory entry), where supported.
    #[cfg(unix)]
    if let Some(dir) = path.parent() {
        std::fs::File::open(dir)?.sync_all()?;
    }
    Ok(())
}

/// Returns the database key stored at `path`, unwrapping it with `vault`.
///
/// If the file does not exist and `data_exists` is false, a new random key
/// is generated, wrapped, written atomically, read back and unwrapped again
/// before it is returned: data is never encrypted under a key that the
/// vault cannot recover. If the file is missing while `data_exists`, this
/// fails with [`KeyFileError::Missing`] rather than inventing a key.
pub fn load_or_create_key(
    vault: &dyn VaultPort,
    path: &Path,
    purpose: &str,
    data_exists: bool,
) -> Result<AeadKey, KeyFileError> {
    match std::fs::read(path) {
        Ok(bytes) => unwrap_key(vault, purpose, &bytes),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if data_exists {
                return Err(KeyFileError::Missing(path.to_path_buf()));
            }
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir).map_err(|e| KeyFileError::Io(e.to_string()))?;
            }
            let key = AeadKey::generate().map_err(|e| VaultError::Backend(e.to_string()))?;
            let wrapped = vault.wrap(purpose, key.expose_secret())?;
            let file = encode(vault.info().backend, &wrapped)?;
            write_atomically(path, &file).map_err(|e| KeyFileError::Io(e.to_string()))?;
            // Round trip through the disk before trusting it.
            let stored = std::fs::read(path).map_err(|e| KeyFileError::Io(e.to_string()))?;
            let back = unwrap_key(vault, purpose, &stored)?;
            if back.expose_secret() != key.expose_secret() {
                return Err(KeyFileError::Damaged(
                    "the key store returned a different key".into(),
                ));
            }
            Ok(key)
        }
        Err(e) => Err(KeyFileError::Io(e.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FileKekStore, KekVault};

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pd-vault-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn creates_once_then_reloads_the_same_key() -> Result<(), KeyFileError> {
        let d = dir("reload");
        let vault = KekVault::new(FileKekStore::new(&d));
        let path = d.join(KEY_FILE);
        let k1 = load_or_create_key(&vault, &path, "database", false)?;
        // A fresh vault instance (as after a restart) reads the same key.
        let vault2 = KekVault::new(FileKekStore::new(&d));
        let k2 = load_or_create_key(&vault2, &path, "database", true)?;
        assert_eq!(k1.expose_secret(), k2.expose_secret());
        // The file never contains the raw key.
        let raw = std::fs::read(&path).map_err(|e| KeyFileError::Io(e.to_string()))?;
        assert!(!raw.windows(KEY_LEN).any(|w| w == k1.expose_secret()));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(d.join(crate::KEK_FILE))
                .map_err(|e| KeyFileError::Io(e.to_string()))?;
            assert_eq!(mode.permissions().mode() & 0o777, 0o600);
        }
        let _ = std::fs::remove_dir_all(&d);
        Ok(())
    }

    #[test]
    fn refuses_to_invent_a_key_for_existing_data() {
        let d = dir("missing");
        let vault = KekVault::new(FileKekStore::new(&d));
        let r = load_or_create_key(&vault, &d.join(KEY_FILE), "database", true);
        assert!(matches!(r, Err(KeyFileError::Missing(_))));
        assert!(!d.join(KEY_FILE).exists());
    }

    #[test]
    fn wrong_purpose_kek_or_tampering_is_rejected() -> Result<(), KeyFileError> {
        let d = dir("tamper");
        let vault = KekVault::new(FileKekStore::new(&d));
        let path = d.join(KEY_FILE);
        load_or_create_key(&vault, &path, "database", false)?;

        // Another purpose cannot unwrap it.
        assert!(matches!(
            load_or_create_key(&vault, &path, "other", true),
            Err(KeyFileError::Vault(VaultError::CannotUnwrap(_)))
        ));

        // A flipped bit in the wrapped key is detected.
        let mut bytes = std::fs::read(&path).map_err(|e| KeyFileError::Io(e.to_string()))?;
        let last = bytes.len() - 1;
        bytes[last] ^= 1;
        std::fs::write(&path, &bytes).map_err(|e| KeyFileError::Io(e.to_string()))?;
        assert!(load_or_create_key(&vault, &path, "database", true).is_err());
        bytes[last] ^= 1;
        std::fs::write(&path, &bytes).map_err(|e| KeyFileError::Io(e.to_string()))?;

        // A different KEK (another machine) cannot unwrap it.
        let other = dir("tamper-other");
        let foreign = KekVault::new(FileKekStore::new(&other));
        assert!(load_or_create_key(&foreign, &path, "database", true).is_err());

        // Garbage and truncation are reported as damage, not panics.
        for bad in [
            &b""[..],
            b"PDWK",
            b"PDWK\x01\x05ab",
            b"XXXX\x01\x00k",
            b"PDWK\x02\x00k",
        ] {
            std::fs::write(&path, bad).map_err(|e| KeyFileError::Io(e.to_string()))?;
            assert!(matches!(
                load_or_create_key(&vault, &path, "database", true),
                Err(KeyFileError::Damaged(_))
            ));
        }
        let _ = std::fs::remove_dir_all(&d);
        let _ = std::fs::remove_dir_all(&other);
        Ok(())
    }

    #[test]
    fn wrong_backend_is_named() -> Result<(), KeyFileError> {
        let d = dir("backend");
        let path = d.join(KEY_FILE);
        std::fs::create_dir_all(&d).map_err(|e| KeyFileError::Io(e.to_string()))?;
        std::fs::write(&path, encode("Windows DPAPI", b"blob")?)
            .map_err(|e| KeyFileError::Io(e.to_string()))?;
        let vault = KekVault::new(FileKekStore::new(&d));
        match load_or_create_key(&vault, &path, "database", true) {
            Err(KeyFileError::WrongBackend { found, .. }) => assert_eq!(found, "Windows DPAPI"),
            other => panic!("{:?}", other.err()),
        }
        let _ = std::fs::remove_dir_all(&d);
        Ok(())
    }
}
