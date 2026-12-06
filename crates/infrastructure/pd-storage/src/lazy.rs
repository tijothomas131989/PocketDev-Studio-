//! Opens the database on first use, on whichever background worker first
//! needs it, so the UI thread never waits for the key store or the file.

use std::sync::{Arc, OnceLock};

use pd_ports::{BoxFuture, KeyValueStore, StorageError};

use crate::db::EncryptedDb;

type Opener = Box<dyn Fn() -> Result<EncryptedDb, StorageError> + Send + Sync>;

/// A [`KeyValueStore`] that opens its [`EncryptedDb`] once, on first use.
/// If opening fails, every later call reports the same error (the app keeps
/// running without persistence rather than retrying in a loop).
pub struct LazyStore {
    key_protection: String,
    opener: Opener,
    db: OnceLock<Result<Arc<EncryptedDb>, StorageError>>,
}

impl std::fmt::Debug for LazyStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LazyStore")
            .field("key_protection", &self.key_protection)
            .field("opened", &self.db.get().map(Result::is_ok))
            .finish_non_exhaustive()
    }
}

impl LazyStore {
    /// `key_protection` describes the vault that protects the database key,
    /// for Diagnostics (for example "Windows DPAPI (bound to your OS user account)").
    pub fn new(
        key_protection: impl Into<String>,
        opener: impl Fn() -> Result<EncryptedDb, StorageError> + Send + Sync + 'static,
    ) -> Self {
        Self {
            key_protection: key_protection.into(),
            opener: Box::new(opener),
            db: OnceLock::new(),
        }
    }

    /// The database, opening it if this is the first call. Blocks: call it
    /// from a background worker.
    pub fn db(&self) -> Result<Arc<EncryptedDb>, StorageError> {
        self.db
            .get_or_init(|| (self.opener)().map(Arc::new))
            .clone()
    }

    pub fn key_protection(&self) -> &str {
        &self.key_protection
    }
}

impl KeyValueStore for LazyStore {
    fn get<'a>(
        &'a self,
        namespace: &'a str,
        key: &'a str,
    ) -> BoxFuture<'a, Result<Option<Vec<u8>>, StorageError>> {
        Box::pin(async move { self.db()?.get(namespace, key) })
    }

    fn put<'a>(
        &'a self,
        namespace: &'a str,
        key: &'a str,
        value: Vec<u8>,
    ) -> BoxFuture<'a, Result<(), StorageError>> {
        Box::pin(async move { self.db()?.put(namespace, key, &value) })
    }

    fn delete<'a>(
        &'a self,
        namespace: &'a str,
        key: &'a str,
    ) -> BoxFuture<'a, Result<(), StorageError>> {
        Box::pin(async move { self.db()?.delete(namespace, key) })
    }
}
