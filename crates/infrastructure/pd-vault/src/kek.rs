//! Wrapping under a key-encryption key (KEK).

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use pd_crypto::{AeadKey, KEY_LEN, decrypt, encrypt};
use pd_ports::{VaultError, VaultInfo, VaultPort, VaultProtection};
use zeroize::Zeroizing;

/// Somewhere a KEK can live. Implementations create it on first use.
pub trait KekStore: Send + Sync {
    fn info(&self) -> VaultInfo;

    /// Returns the KEK, creating and storing a random one if none exists.
    fn load_or_create(&self) -> Result<AeadKey, VaultError>;
}

/// A [`VaultPort`] that wraps with AES-256-GCM under a KEK from `S`. The
/// purpose string is authenticated, so a blob wrapped for one purpose does
/// not unwrap for another.
pub struct KekVault<S: KekStore> {
    store: S,
    kek: OnceLock<Result<AeadKey, VaultError>>,
}

impl<S: KekStore + std::fmt::Debug> std::fmt::Debug for KekVault<S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KekVault")
            .field("store", &self.store)
            .finish_non_exhaustive()
    }
}

impl<S: KekStore> KekVault<S> {
    pub fn new(store: S) -> Self {
        Self {
            store,
            kek: OnceLock::new(),
        }
    }

    fn kek(&self) -> Result<&AeadKey, VaultError> {
        self.kek
            .get_or_init(|| self.store.load_or_create())
            .as_ref()
            .map_err(Clone::clone)
    }
}

fn aad(purpose: &str) -> Vec<u8> {
    let mut a = b"pocketdev-vault-v1:".to_vec();
    a.extend_from_slice(purpose.as_bytes());
    a
}

impl<S: KekStore> VaultPort for KekVault<S> {
    fn info(&self) -> VaultInfo {
        self.store.info()
    }

    fn wrap(&self, purpose: &str, secret: &[u8]) -> Result<Vec<u8>, VaultError> {
        encrypt(self.kek()?, &aad(purpose), secret).map_err(|e| VaultError::Backend(e.to_string()))
    }

    fn unwrap(&self, purpose: &str, wrapped: &[u8]) -> Result<Zeroizing<Vec<u8>>, VaultError> {
        let plain = decrypt(self.kek()?, &aad(purpose), wrapped)
            .map_err(|e| VaultError::CannotUnwrap(e.to_string()))?;
        Ok(Zeroizing::new(plain.expose_secret().to_vec()))
    }
}

/// File name of the software KEK.
pub const KEK_FILE: &str = "vault-software.kek";

/// Keeps the KEK in a file readable only by the current user (mode 0600 on
/// Unix). This protects against other users, not against anything running
/// as this user; Diagnostics says so. Used on Linux, which is a development
/// and CI target without an OS key store.
#[derive(Debug, Clone)]
pub struct FileKekStore {
    path: PathBuf,
}

impl FileKekStore {
    pub fn new(dir: &Path) -> Self {
        Self {
            path: dir.join(KEK_FILE),
        }
    }
}

impl KekStore for FileKekStore {
    fn info(&self) -> VaultInfo {
        VaultInfo {
            backend: "Software key file",
            protection: VaultProtection::SoftwareFile,
        }
    }

    fn load_or_create(&self) -> Result<AeadKey, VaultError> {
        let io = |what: &str, e: std::io::Error| {
            VaultError::Unavailable(format!("{what} {}: {e}", self.path.display()))
        };
        match std::fs::read(&self.path) {
            Ok(bytes) => {
                let bytes = Zeroizing::new(bytes);
                AeadKey::from_slice(&bytes)
                    .map_err(|e| VaultError::CannotUnwrap(format!("damaged key file: {e}")))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if let Some(dir) = self.path.parent() {
                    std::fs::create_dir_all(dir)
                        .map_err(|e| io("cannot create the folder of", e))?;
                }
                let kek = AeadKey::generate().map_err(|e| VaultError::Backend(e.to_string()))?;
                // create_new: never replace a KEK another process just wrote.
                let mut options = std::fs::OpenOptions::new();
                options.write(true).create_new(true);
                #[cfg(unix)]
                std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
                match options.open(&self.path) {
                    Ok(mut f) => {
                        f.write_all(kek.expose_secret())
                            .map_err(|e| io("cannot write", e))?;
                        f.sync_all().map_err(|e| io("cannot sync", e))?;
                        Ok(kek)
                    }
                    // Lost a race: use the winner's key.
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                        self.load_or_create()
                    }
                    Err(e) => Err(io("cannot create", e)),
                }
            }
            Err(e) => Err(io("cannot read", e)),
        }
    }
}

const _: () = assert!(KEY_LEN == 32);
