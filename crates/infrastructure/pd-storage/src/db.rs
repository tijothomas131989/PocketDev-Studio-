//! The encrypted database connection.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use pd_crypto::AeadKey;
use pd_ports::{BoxFuture, KeyValueStore, StorageError};
use rusqlite::{Connection, ErrorCode, OpenFlags, OptionalExtension, params};
use zeroize::Zeroizing;

use crate::migrations::{MIGRATIONS, SCHEMA_VERSION};

/// File name of the app database inside the app's data directory.
pub const DATABASE_FILE: &str = "pocketdev.db";

/// What the database reports about itself (shown in Diagnostics).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DbStatus {
    /// SQLCipher version, for example "4.20.0 community".
    pub cipher_version: String,
    /// SQLCipher's crypto provider, for example "openssl".
    pub cipher_provider: String,
    pub sqlite_version: String,
    /// "wal" for file databases.
    pub journal_mode: String,
    pub schema_version: u32,
    /// Every page's HMAC verified and SQLite's `quick_check` passed.
    pub integrity_ok: bool,
    /// An FTS5 query and a `sqlite-vec` nearest-neighbour query returned the
    /// expected rows.
    pub search_ok: bool,
}

/// An open SQLCipher database. All access goes through one connection
/// behind a mutex; callers run on background workers.
pub struct EncryptedDb {
    conn: Mutex<Connection>,
    path: Option<PathBuf>,
}

impl std::fmt::Debug for EncryptedDb {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EncryptedDb")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

fn backend(e: &rusqlite::Error) -> StorageError {
    StorageError::Backend(e.to_string())
}

/// Auto-extensions reach only connections opened after registration, so
/// this runs before every open.
fn register_extensions() -> Result<(), StorageError> {
    pd_platform_sqlite::register_static_extensions().map_err(StorageError::Unavailable)
}

/// `PRAGMA key` value for a raw 256-bit key: `x'<64 hex digits>'`. SQLCipher
/// uses such a key as is, without its passphrase KDF.
fn raw_key_literal(key: &AeadKey) -> Zeroizing<String> {
    let mut s = Zeroizing::new(String::with_capacity(67));
    s.push_str("x'");
    for b in key.expose_secret() {
        // Writing to a String cannot fail.
        let _ = write!(s, "{b:02X}");
    }
    s.push('\'');
    s
}

impl EncryptedDb {
    /// Opens (or creates) the database at `path` with `key`, then applies
    /// pending migrations. A wrong key is reported as `Unavailable`, never
    /// "fixed" by recreating the file.
    pub fn open(path: &Path, key: &AeadKey) -> Result<Self, StorageError> {
        register_extensions()?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| {
                StorageError::Unavailable(format!("cannot create {}: {e}", dir.display()))
            })?;
        }
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE
                | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(|e| StorageError::Unavailable(e.to_string()))?;
        Self::init(conn, key, Some(path.to_path_buf()), true)
    }

    /// An encrypted in-memory database (tests and previews).
    pub fn open_in_memory(key: &AeadKey) -> Result<Self, StorageError> {
        register_extensions()?;
        let conn =
            Connection::open_in_memory().map_err(|e| StorageError::Unavailable(e.to_string()))?;
        Self::init(conn, key, None, false)
    }

    fn init(
        conn: Connection,
        key: &AeadKey,
        path: Option<PathBuf>,
        wal: bool,
    ) -> Result<Self, StorageError> {
        conn.pragma_update(None, "key", &*raw_key_literal(key))
            .map_err(|e| backend(&e))?;

        // Guard against a build that silently linked plain SQLite.
        let cipher: Option<String> = conn
            .query_row("PRAGMA cipher_version", [], |r| r.get(0))
            .optional()
            .map_err(|e| backend(&e))?;
        if cipher.as_deref().is_none_or(str::is_empty) {
            return Err(StorageError::Unavailable(
                "this build has no SQLCipher".into(),
            ));
        }

        // The first real read decrypts page 1: this is where a wrong key or a
        // foreign file shows up.
        if let Err(e) = conn.query_row("SELECT count(*) FROM sqlite_master", [], |r| {
            r.get::<_, i64>(0)
        }) {
            return Err(match e.sqlite_error_code() {
                Some(ErrorCode::NotADatabase) => StorageError::Unavailable(
                    "the database key does not match this database (or the file is not a PocketDev database)".into(),
                ),
                _ => backend(&e),
            });
        }

        conn.busy_timeout(Duration::from_secs(5))
            .map_err(|e| backend(&e))?;
        if wal {
            let mode: String = conn
                .query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))
                .map_err(|e| backend(&e))?;
            if !mode.eq_ignore_ascii_case("wal") {
                return Err(StorageError::Unavailable(format!(
                    "WAL mode refused (journal mode {mode})"
                )));
            }
        }
        // FULL: a write is on disk when the call returns, even across a power
        // loss. Writes are small and rare today; revisit for bulk data.
        conn.pragma_update(None, "synchronous", "FULL")
            .map_err(|e| backend(&e))?;
        conn.pragma_update(None, "foreign_keys", "ON")
            .map_err(|e| backend(&e))?;

        let db = Self {
            conn: Mutex::new(conn),
            path,
        };
        db.migrate()?;
        Ok(db)
    }

    fn lock(&self) -> MutexGuard<'_, Connection> {
        // A panic while holding the lock cannot leave SQLite inconsistent
        // (statements are atomic), so a poisoned lock is still usable.
        self.conn
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The schema version stored in the file.
    pub fn schema_version(&self) -> Result<u32, StorageError> {
        self.lock()
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .map_err(|e| backend(&e))
    }

    fn migrate(&self) -> Result<(), StorageError> {
        let found = self.schema_version()?;
        if found > SCHEMA_VERSION {
            return Err(StorageError::NewerSchema {
                found,
                supported: SCHEMA_VERSION,
            });
        }
        let mut conn = self.lock();
        for m in MIGRATIONS.iter().filter(|m| m.version > found) {
            let tx = conn.transaction().map_err(|e| backend(&e))?;
            tx.execute_batch(m.sql).map_err(|e| {
                StorageError::Backend(format!("migration {} ({}) failed: {e}", m.version, m.name))
            })?;
            tx.pragma_update(None, "user_version", m.version)
                .map_err(|e| backend(&e))?;
            tx.commit().map_err(|e| backend(&e))?;
        }
        Ok(())
    }

    pub fn get(&self, namespace: &str, key: &str) -> Result<Option<Vec<u8>>, StorageError> {
        self.lock()
            .query_row(
                "SELECT value FROM kv WHERE namespace = ?1 AND key = ?2",
                params![namespace, key],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| backend(&e))
    }

    pub fn put(&self, namespace: &str, key: &str, value: &[u8]) -> Result<(), StorageError> {
        self.lock()
            .execute(
                "INSERT INTO kv (namespace, key, value) VALUES (?1, ?2, ?3)
                 ON CONFLICT (namespace, key) DO UPDATE SET
                     value = excluded.value,
                     updated_at_ms = CAST(unixepoch('subsec') * 1000 AS INTEGER)",
                params![namespace, key, value],
            )
            .map(drop)
            .map_err(|e| backend(&e))
    }

    pub fn delete(&self, namespace: &str, key: &str) -> Result<(), StorageError> {
        self.lock()
            .execute(
                "DELETE FROM kv WHERE namespace = ?1 AND key = ?2",
                params![namespace, key],
            )
            .map(drop)
            .map_err(|e| backend(&e))
    }

    /// Moves WAL contents into the main file (used by tests that inspect
    /// the file, and before backups).
    pub fn checkpoint(&self) -> Result<(), StorageError> {
        self.lock()
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
            .map_err(|e| backend(&e))
    }

    /// Versions, journal mode, integrity and a search smoke test. Reads
    /// every page, so it takes time proportional to the database size.
    pub fn status(&self) -> Result<DbStatus, StorageError> {
        let conn = self.lock();
        let text = |sql: &str| -> Result<String, StorageError> {
            conn.query_row(sql, [], |r| r.get(0))
                .map_err(|e| backend(&e))
        };
        let cipher_version = text("PRAGMA cipher_version")?;
        let cipher_provider = text("PRAGMA cipher_provider")?;
        let sqlite_version = text("SELECT sqlite_version()")?;
        let journal_mode = text("PRAGMA journal_mode")?;
        let schema_version: u32 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .map_err(|e| backend(&e))?;

        // cipher_integrity_check returns one row per bad page (none if all
        // HMACs verify); quick_check returns the single row "ok".
        let mut bad_pages = 0usize;
        {
            let mut stmt = conn
                .prepare("PRAGMA cipher_integrity_check")
                .map_err(|e| backend(&e))?;
            let mut rows = stmt.query([]).map_err(|e| backend(&e))?;
            while rows.next().map_err(|e| backend(&e))?.is_some() {
                bad_pages += 1;
            }
        }
        let quick = text("PRAGMA quick_check")?;
        let integrity_ok = bad_pages == 0 && quick == "ok";

        let search_ok = search_smoke_test(&conn).map_err(|e| backend(&e))?;
        Ok(DbStatus {
            cipher_version,
            cipher_provider,
            sqlite_version,
            journal_mode,
            schema_version,
            integrity_ok,
            search_ok,
        })
    }
}

/// FTS5 and vector search on temporary tables (never written to the file).
fn search_smoke_test(conn: &Connection) -> rusqlite::Result<bool> {
    conn.execute_batch(
        "CREATE VIRTUAL TABLE temp.pd_fts_probe USING fts5(body);
         INSERT INTO temp.pd_fts_probe (body) VALUES
             ('encrypted storage for the editor'), ('terminal sessions');
         CREATE VIRTUAL TABLE temp.pd_vec_probe USING vec0(embedding float[3]);
         INSERT INTO temp.pd_vec_probe (rowid, embedding) VALUES
             (1, '[1, 0, 0]'), (2, '[0, 1, 0]'), (3, '[0, 0, 1]');",
    )?;
    let result = (|| {
        let fts: i64 = conn.query_row(
            "SELECT rowid FROM temp.pd_fts_probe WHERE pd_fts_probe MATCH 'editor'",
            [],
            |r| r.get(0),
        )?;
        let nearest: i64 = conn.query_row(
            "SELECT rowid FROM temp.pd_vec_probe WHERE embedding MATCH '[0.1, 0.9, 0.2]'
             ORDER BY distance LIMIT 1",
            [],
            |r| r.get(0),
        )?;
        Ok(fts == 1 && nearest == 2)
    })();
    conn.execute_batch("DROP TABLE temp.pd_fts_probe; DROP TABLE temp.pd_vec_probe;")?;
    result
}

impl KeyValueStore for EncryptedDb {
    fn get<'a>(
        &'a self,
        namespace: &'a str,
        key: &'a str,
    ) -> BoxFuture<'a, Result<Option<Vec<u8>>, StorageError>> {
        Box::pin(async move { EncryptedDb::get(self, namespace, key) })
    }

    fn put<'a>(
        &'a self,
        namespace: &'a str,
        key: &'a str,
        value: Vec<u8>,
    ) -> BoxFuture<'a, Result<(), StorageError>> {
        Box::pin(async move { EncryptedDb::put(self, namespace, key, &value) })
    }

    fn delete<'a>(
        &'a self,
        namespace: &'a str,
        key: &'a str,
    ) -> BoxFuture<'a, Result<(), StorageError>> {
        Box::pin(async move { EncryptedDb::delete(self, namespace, key) })
    }
}
