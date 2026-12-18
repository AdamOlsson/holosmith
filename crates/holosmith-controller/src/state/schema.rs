//! The database's one embedded schema, the constant `version` reports, and the refusal sentence.
//!
//! There are no migrations (ADR-0202): `schema.sql` is the current schema for every new database,
//! and `SCHEMA_VERSION` is a literal because `version --json` must answer without opening a
//! database. A database whose recorded version differs is refused with [`mismatch_sentence`], the
//! one spelling used by both `Database::open` and `doctor`.

use std::path::Path;

/// The schema version this binary creates and reports.
pub const SCHEMA_VERSION: u32 = 11;

/// The current database schema, embedded at compile time.
pub const SCHEMA_SQL: &str = include_str!("../../schema.sql");

/// The one sentence an operator reads when a database records another schema version.
///
/// `Database::open` returns it in [`crate::state::db::DbError::SchemaMismatch`] and `doctor` prints it
/// as its database failure, so the two cannot drift.
pub fn mismatch_sentence(database: &Path, recorded: u32) -> String {
    let data_directory = database
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    format!(
        "the database at {} records schema {recorded}, and this build uses schema \
         {SCHEMA_VERSION}: this build does not migrate old databases — delete and recreate \
         the data directory {}",
        database.display(),
        data_directory.display()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mismatch_sentence_names_the_database_and_data_directory() {
        let database = Path::new("/var/lib/holosmith/data/app.db");
        assert_eq!(
            mismatch_sentence(database, 10),
            "the database at /var/lib/holosmith/data/app.db records schema 10, and this build uses schema 11: \
             this build does not migrate old databases — delete and recreate the data directory \
             /var/lib/holosmith/data"
        );
    }

    #[test]
    fn the_embedded_schema_has_the_current_tables_only() {
        for table in [
            "CREATE TABLE schema_version",
            "CREATE TABLE sessions",
            "CREATE TABLE events",
            "CREATE TABLE terminal_chunks",
        ] {
            assert!(SCHEMA_SQL.contains(table), "schema.sql is missing {table}");
        }
        for removed in ["CREATE TABLE hosts", "CREATE TABLE push_subscriptions"] {
            assert!(
                !SCHEMA_SQL.contains(removed),
                "schema.sql still creates {removed}"
            );
        }
    }
}
