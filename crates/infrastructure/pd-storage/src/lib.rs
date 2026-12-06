//! # pd-storage
//!
//! The app's local database: SQLite encrypted page by page with SQLCipher
//! (AES-256, HMAC-SHA512 per page), in WAL mode, with ordered migrations,
//! FTS5 full-text search and `sqlite-vec` vector search compiled in
//! (`FOUNDATION_PLAN` §3, milestone 0.7).
//!
//! The database key is a random 256-bit key from the vault (`pd-vault`),
//! passed to SQLCipher as raw bytes, so no password KDF runs at open.
#![forbid(unsafe_code)]

mod db;
mod export;
mod lazy;
mod migrations;
mod probe;

pub use db::{DATABASE_FILE, DbStatus, EncryptedDb};
pub use export::FolderExporter;
pub use lazy::LazyStore;
pub use migrations::{MIGRATIONS, Migration, SCHEMA_VERSION};
pub use probe::StorageProbe;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use pd_ports::{StorageError, VaultPort};

/// The app database in `data_dir`, keyed by a database key that `vault`
/// wraps (`pocketdev.key` next to it). Nothing happens until first use,
/// which must be on a background worker. Used by every native composition
/// root, so all platforms open storage the same way.
pub fn open_app_store(data_dir: PathBuf, vault: Arc<dyn VaultPort>) -> LazyStore {
    let info = vault.info().to_string();
    LazyStore::new(info, move || {
        private_dir(&data_dir).map_err(|e| {
            StorageError::Unavailable(format!("cannot prepare {}: {e}", data_dir.display()))
        })?;
        let db_path = data_dir.join(DATABASE_FILE);
        let key = pd_vault::load_or_create_key(
            &*vault,
            &data_dir.join(pd_vault::KEY_FILE),
            "database",
            db_path.exists(),
        )
        .map_err(|e| StorageError::Unavailable(e.to_string()))?;
        EncryptedDb::open(&db_path, &key)
    })
}

/// Creates `dir` if needed and, on Unix, makes it accessible to the current
/// user only (0700), so other accounts cannot even list or copy the
/// (encrypted) files. Windows user profile folders are private by default.
fn private_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}
