//! Milestone 0.7 gate, on a real database file:
//! - the file is unreadable without the key (no plaintext, no SQLite header,
//!   plain SQLite and a wrong key both fail);
//! - every page is authenticated (a flipped byte is detected);
//! - WAL mode, migrations, the newer-schema guard and the integrity check;
//! - FTS5 and `sqlite-vec` smoke queries;
//! - the full stack: vault-wrapped key file → database → restart.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::sync::Arc;
use std::task::{Context, Poll, Waker};

use pd_crypto::AeadKey;
use pd_ports::{HealthProbe, KeyValueStore, StorageError};
use pd_storage::{DATABASE_FILE, EncryptedDb, SCHEMA_VERSION, StorageProbe, open_app_store};
use pd_vault::{FileKekStore, KEY_FILE, KekVault};

const MARKER: &str = "PLAINTEXT-MARKER-4b1d0c9e";

/// The adapters' futures never wait on anything, so one poll completes them.
fn now<T>(f: impl Future<Output = T>) -> T {
    let mut f = pin!(f);
    match f.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(v) => v,
        Poll::Pending => panic!("storage future did not complete synchronously"),
    }
}

fn temp_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("pd-storage-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn all_file_bytes(dir: &Path) -> Vec<(String, Vec<u8>)> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|e| {
            let e = e.unwrap();
            (
                e.file_name().to_string_lossy().into_owned(),
                std::fs::read(e.path()).unwrap(),
            )
        })
        .collect()
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

#[test]
fn file_is_unreadable_without_the_key() {
    let dir = temp_dir("unreadable");
    let path = dir.join(DATABASE_FILE);
    let key = AeadKey::generate().unwrap();
    {
        let db = EncryptedDb::open(&path, &key).unwrap();
        db.put("settings", "marker", MARKER.as_bytes()).unwrap();
        // Before the checkpoint the row sits in the WAL file: check it too.
        for (name, bytes) in all_file_bytes(&dir) {
            assert!(!contains(&bytes, MARKER.as_bytes()), "plaintext in {name}");
        }
        db.checkpoint().unwrap();
    }
    for (name, bytes) in all_file_bytes(&dir) {
        assert!(!contains(&bytes, MARKER.as_bytes()), "plaintext in {name}");
        assert!(
            !contains(&bytes, b"settings"),
            "namespace in clear in {name}"
        );
        assert!(
            !bytes.starts_with(b"SQLite format 3"),
            "{name} has a plain SQLite header"
        );
    }

    // Plain SQLite (no key) cannot read it.
    let plain = rusqlite::Connection::open(&path).unwrap();
    let err = plain
        .query_row("SELECT count(*) FROM sqlite_master", [], |r| {
            r.get::<_, i64>(0)
        })
        .unwrap_err();
    assert_eq!(
        err.sqlite_error_code(),
        Some(rusqlite::ErrorCode::NotADatabase),
        "{err}"
    );
    drop(plain);

    // Neither can a wrong key, and the error says what happened.
    let wrong = AeadKey::generate().unwrap();
    match EncryptedDb::open(&path, &wrong) {
        Err(StorageError::Unavailable(msg)) => assert!(msg.contains("does not match"), "{msg}"),
        other => panic!("wrong key opened the database: {other:?}"),
    }

    // The right key still reads the value (the failed attempts changed nothing).
    let db = EncryptedDb::open(&path, &key).unwrap();
    assert_eq!(
        db.get("settings", "marker").unwrap().as_deref(),
        Some(MARKER.as_bytes())
    );
    drop(db);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn status_reports_wal_schema_integrity_and_search() {
    let dir = temp_dir("status");
    let key = AeadKey::generate().unwrap();
    let db = EncryptedDb::open(&dir.join(DATABASE_FILE), &key).unwrap();
    let s = db.status().unwrap();
    assert!(s.cipher_version.starts_with('4'), "{s:?}");
    assert_eq!(s.cipher_provider, "openssl");
    assert_eq!(s.journal_mode, "wal");
    assert_eq!(s.schema_version, SCHEMA_VERSION);
    assert!(s.integrity_ok, "{s:?}");
    assert!(s.search_ok, "{s:?}");
    // The smoke test leaves nothing behind.
    let s2 = db.status().unwrap();
    assert!(s2.search_ok);
    drop(db);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_flipped_byte_on_disk_is_detected() {
    let dir = temp_dir("tamper");
    let path = dir.join(DATABASE_FILE);
    let key = AeadKey::generate().unwrap();
    {
        let db = EncryptedDb::open(&path, &key).unwrap();
        for i in 0..200 {
            db.put("bulk", &format!("k{i}"), &[7u8; 64]).unwrap();
        }
        db.checkpoint().unwrap();
    }
    let mut bytes = std::fs::read(&path).unwrap();
    assert!(
        bytes.len() >= 3 * 4096,
        "expected several pages, got {}",
        bytes.len()
    );
    bytes[4096 + 100] ^= 0x01; // inside page 2
    std::fs::write(&path, &bytes).unwrap();

    // Either the open fails or the integrity check reports the bad page;
    // what must never happen is a clean bill of health.
    if let Ok(db) = EncryptedDb::open(&path, &key)
        && let Ok(s) = db.status()
    {
        assert!(!s.integrity_ok, "tampering not detected: {s:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_newer_schema_is_refused_not_downgraded() {
    let dir = temp_dir("newer");
    let path = dir.join(DATABASE_FILE);
    let key = AeadKey::generate().unwrap();
    drop(EncryptedDb::open(&path, &key).unwrap());
    {
        // Simulate a file written by a future version.
        let c = rusqlite::Connection::open(&path).unwrap();
        let hex: String = key.expose_secret().iter().fold(String::new(), |mut s, b| {
            use std::fmt::Write as _;
            let _ = write!(s, "{b:02X}");
            s
        });
        c.pragma_update(None, "key", format!("x'{hex}'")).unwrap();
        c.pragma_update(None, "user_version", SCHEMA_VERSION + 1)
            .unwrap();
    }
    assert_eq!(
        EncryptedDb::open(&path, &key).unwrap_err(),
        StorageError::NewerSchema {
            found: SCHEMA_VERSION + 1,
            supported: SCHEMA_VERSION
        }
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn key_value_semantics_through_the_port() {
    let key = AeadKey::generate().unwrap();
    let db = EncryptedDb::open_in_memory(&key).unwrap();
    let store: &dyn KeyValueStore = &db;
    assert_eq!(now(store.get("a", "k")).unwrap(), None);
    now(store.put("a", "k", b"1".to_vec())).unwrap();
    now(store.put("b", "k", b"2".to_vec())).unwrap();
    now(store.put("a", "k", b"3".to_vec())).unwrap(); // overwrite
    assert_eq!(
        now(store.get("a", "k")).unwrap().as_deref(),
        Some(&b"3"[..])
    );
    assert_eq!(
        now(store.get("b", "k")).unwrap().as_deref(),
        Some(&b"2"[..])
    );
    now(store.delete("a", "k")).unwrap();
    now(store.delete("a", "k")).unwrap(); // deleting twice is fine
    assert_eq!(now(store.get("a", "k")).unwrap(), None);
    // Arbitrary bytes, including NUL and invalid UTF-8, round-trip.
    let blob: Vec<u8> = (0..=255).collect();
    now(store.put("a", "blob", blob.clone())).unwrap();
    assert_eq!(now(store.get("a", "blob")).unwrap(), Some(blob));
}

/// The composition used by the apps: a vault-wrapped key file, a lazily
/// opened database and the health probe, across a simulated restart.
#[test]
fn full_stack_survives_a_restart() {
    let dir = temp_dir("stack");
    // Exactly what the apps do (the Linux vault: a KEK file in `dir`).
    let make_store = |dir: PathBuf| {
        open_app_store(
            dir.clone(),
            Arc::new(KekVault::new(FileKekStore::new(&dir))),
        )
    };

    let store = Arc::new(make_store(dir.clone()));
    now(store.put("settings", "appearance", b"violet-dark".to_vec())).unwrap();
    let report = now(StorageProbe {
        store: store.clone(),
    }
    .run());
    assert!(report.passed, "{}", report.detail);
    assert!(report.detail.contains("SQLCipher 4"), "{}", report.detail);
    assert!(report.detail.contains("WAL"), "{}", report.detail);
    assert!(
        report.detail.contains("file permissions only"),
        "{}",
        report.detail
    );
    drop(store);

    // "Restart": new vault, new store, same directory.
    let store = make_store(dir.clone());
    assert_eq!(
        now(store.get("settings", "appearance")).unwrap().as_deref(),
        Some(&b"violet-dark"[..])
    );
    drop(store);

    // Losing the key file must not silently create a new, empty database.
    std::fs::remove_file(dir.join(KEY_FILE)).unwrap();
    let store = make_store(dir.clone());
    match now(store.get("settings", "appearance")) {
        Err(StorageError::Unavailable(msg)) => assert!(msg.contains("missing"), "{msg}"),
        other => panic!("expected a missing-key error, got {other:?}"),
    }
    let report = now(StorageProbe {
        store: Arc::new(store),
    }
    .run());
    assert!(!report.passed);
    let _ = std::fs::remove_dir_all(&dir);
}
