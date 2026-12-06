//! Schema migrations. Append-only: a released migration is never edited or
//! removed, because devices in the field have already applied it. The
//! schema version is SQLite's `user_version`.

/// One schema step.
#[derive(Debug, Clone, Copy)]
pub struct Migration {
    /// 1, 2, 3, … with no gaps.
    pub version: u32,
    pub name: &'static str,
    pub sql: &'static str,
}

/// Every migration, oldest first.
pub const MIGRATIONS: &[Migration] = &[Migration {
    version: 1,
    name: "key-value store",
    sql: "CREATE TABLE kv (
              namespace     TEXT    NOT NULL,
              key           TEXT    NOT NULL,
              value         BLOB    NOT NULL,
              updated_at_ms INTEGER NOT NULL
                  DEFAULT (CAST(unixepoch('subsec') * 1000 AS INTEGER)),
              PRIMARY KEY (namespace, key)
          ) WITHOUT ROWID;",
}];

/// The schema version this build creates and understands.
pub const SCHEMA_VERSION: u32 = MIGRATIONS[MIGRATIONS.len() - 1].version;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_contiguous_from_one() {
        for (i, m) in MIGRATIONS.iter().enumerate() {
            assert_eq!(m.version as usize, i + 1, "{}", m.name);
            assert!(!m.sql.trim().is_empty());
        }
        assert_eq!(SCHEMA_VERSION as usize, MIGRATIONS.len());
    }
}
