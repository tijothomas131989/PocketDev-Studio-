//! "Encrypted storage" self-check row.

use std::sync::Arc;

use pd_ports::{BoxFuture, HealthProbe, ProbeReport};

use crate::lazy::LazyStore;

/// Opens the database if needed, then verifies every page, the schema and
/// search. Light while the database is small; to be revisited (sampled
/// checks) once it holds project data.
#[derive(Debug, Clone)]
pub struct StorageProbe {
    pub store: Arc<LazyStore>,
}

impl HealthProbe for StorageProbe {
    fn name(&self) -> &'static str {
        "Encrypted storage"
    }

    fn run(&self) -> BoxFuture<'_, ProbeReport> {
        Box::pin(async move { self.check() })
    }
}

impl StorageProbe {
    fn check(&self) -> ProbeReport {
        let status = self.store.db().and_then(|db| db.status());
        match status {
            Ok(s) => {
                let passed = s.integrity_ok && s.search_ok;
                let integrity = if s.integrity_ok {
                    "integrity OK"
                } else {
                    "INTEGRITY FAILED"
                };
                let search = if s.search_ok {
                    "FTS5 + vector search OK"
                } else {
                    "SEARCH FAILED"
                };
                ProbeReport {
                    passed,
                    detail: format!(
                        "SQLCipher {} ({}), {}, schema {}, {integrity}, {search}; key: {}",
                        s.cipher_version.split_whitespace().next().unwrap_or("?"),
                        s.cipher_provider,
                        s.journal_mode.to_uppercase(),
                        s.schema_version,
                        self.store.key_protection(),
                    ),
                }
            }
            Err(e) => ProbeReport {
                passed: false,
                detail: format!("{e}; settings will not be saved"),
            },
        }
    }
}
