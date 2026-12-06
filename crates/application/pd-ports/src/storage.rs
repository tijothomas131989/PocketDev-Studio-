//! Key-value storage port. Native builds use an encrypted SQLite database;
//! the web build uses IndexedDB with values encrypted by a non-extractable
//! WebCrypto key. Use cases see only this trait.
//!
//! Operations are asynchronous because the web backend is, and so that
//! native backends do their file I/O on a background worker.

use std::future::Future;
use std::pin::Pin;

/// A boxed future returned by storage operations. `Send` on native targets.
#[cfg(not(target_arch = "wasm32"))]
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
/// A boxed future returned by storage operations (WebAssembly: no `Send`).
#[cfg(target_arch = "wasm32")]
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + 'a>>;

/// Why a storage operation failed. Messages never contain stored values.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum StorageError {
    /// The store could not be opened (no key, wrong key, I/O, quota).
    #[error("storage is unavailable: {0}")]
    Unavailable(String),
    /// The store was written by a newer version of the app.
    #[error(
        "storage was written by a newer version (schema {found}, this build knows {supported})"
    )]
    NewerSchema { found: u32, supported: u32 },
    /// The data failed an integrity or authentication check.
    #[error("stored data is damaged: {0}")]
    Corrupt(String),
    /// Any other backend failure.
    #[error("storage error: {0}")]
    Backend(String),
}

/// A small, durable map from (namespace, key) to bytes, for settings and
/// other app state. Not for large blobs.
pub trait KeyValueStore: Send + Sync {
    /// Returns the stored value, or `None` if the key was never written or
    /// was deleted.
    fn get<'a>(
        &'a self,
        namespace: &'a str,
        key: &'a str,
    ) -> BoxFuture<'a, Result<Option<Vec<u8>>, StorageError>>;

    /// Stores `value` durably (it survives a crash once the future resolves).
    fn put<'a>(
        &'a self,
        namespace: &'a str,
        key: &'a str,
        value: Vec<u8>,
    ) -> BoxFuture<'a, Result<(), StorageError>>;

    /// Removes the key. Deleting a missing key is not an error.
    fn delete<'a>(
        &'a self,
        namespace: &'a str,
        key: &'a str,
    ) -> BoxFuture<'a, Result<(), StorageError>>;
}
