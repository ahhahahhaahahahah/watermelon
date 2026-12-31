//! SQLite database handle.
//!
//! One connection owned by a mutex keeps writes serialized. WAL mode allows the
//! UI to read while a task writes, and the schema is created in its final form:
//! a database from another schema version is recreated, not upgraded.

use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use rusqlite::Connection;
use watermelon_ports::StoreError;

/// Current schema version. A database created with another version is moved
/// aside and recreated: the project is in closed development and does not
/// migrate its schema, but an existing file is kept for inspection instead of
/// being deleted.
pub const SCHEMA_VERSION: i64 = 5;

pub struct Database {
    connection: Mutex<Connection>,
}

impl Database {
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| StoreError::Database(error.to_string()))?;
        }

        if path.exists() {
            let existing =
                Connection::open(path).map_err(|error| StoreError::Database(error.to_string()))?;
            let version: i64 = existing
                .query_row("PRAGMA user_version", [], |row| row.get(0))
                .unwrap_or(0);
            drop(existing);
            if version != SCHEMA_VERSION {
                let backup = path.with_extension(format!("db.bak-{version}"));
                let _ = std::fs::remove_file(&backup);
                let _ = std::fs::rename(path, &backup);
                let _ = std::fs::remove_file(path.with_extension("db-wal"));
                let _ = std::fs::remove_file(path.with_extension("db-shm"));
            }
        }

        let connection =
            Connection::open(path).map_err(|error| StoreError::Database(error.to_string()))?;
        connection
            .execute_batch(
                "PRAGMA journal_mode = WAL;
                 PRAGMA synchronous = NORMAL;
                 PRAGMA foreign_keys = ON;
                 PRAGMA busy_timeout = 5000;",
            )
            .map_err(|error| StoreError::Database(error.to_string()))?;
        let database = Self {
            connection: Mutex::new(connection),
        };
        database.create_schema()?;
        Ok(database)
    }

    pub fn lock(&self) -> Result<MutexGuard<'_, Connection>, StoreError> {
        self.connection
            .lock()
            .map_err(|_| StoreError::Database("database lock poisoned".to_string()))
    }

    fn create_schema(&self) -> Result<(), StoreError> {
        let connection = self.lock()?;
        connection
            .execute_batch(&format!(
                r#"
CREATE TABLE IF NOT EXISTS settings (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    json TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS jobs (
    id TEXT PRIMARY KEY,
    source_json TEXT NOT NULL,
    engine_id TEXT NOT NULL,
    toolchain_set_id TEXT,
    profile_id TEXT,
    output_root_id TEXT,
    title TEXT NOT NULL,
    state TEXT NOT NULL,
    options_json TEXT NOT NULL,
    manifest_total INTEGER NOT NULL,
    materialized_count INTEGER NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    error_code TEXT,
    error_message TEXT,
    naming_json TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS job_manifests (
    job_id TEXT PRIMARY KEY REFERENCES jobs(id) ON DELETE CASCADE,
    payload BLOB NOT NULL
);

CREATE TABLE IF NOT EXISTS job_requests (
    request_id TEXT PRIMARY KEY,
    job_id TEXT NOT NULL REFERENCES jobs(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_job_requests_job ON job_requests(job_id);

CREATE TABLE IF NOT EXISTS tasks (
    id TEXT PRIMARY KEY,
    job_id TEXT NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
    idx INTEGER NOT NULL,
    source_id TEXT NOT NULL,
    url TEXT NOT NULL,
    playlist_url TEXT,
    playlist_index INTEGER,
    title TEXT NOT NULL,
    uploader TEXT,
    host TEXT NOT NULL,
    state TEXT NOT NULL,
    attempts INTEGER NOT NULL,
    error_code TEXT,
    error_message TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    started_at TEXT,
    finished_at TEXT
);

CREATE INDEX IF NOT EXISTS idx_tasks_state ON tasks(state);
CREATE INDEX IF NOT EXISTS idx_tasks_job ON tasks(job_id, idx);

CREATE TABLE IF NOT EXISTS library_entries (
    id TEXT PRIMARY KEY,
    task_id TEXT NOT NULL,
    source_url TEXT NOT NULL,
    source_key TEXT NOT NULL,
    engine_id TEXT NOT NULL,
    title TEXT NOT NULL,
    uploader TEXT,
    duration_seconds INTEGER,
    thumbnail TEXT,
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_library_created ON library_entries(created_at);
CREATE INDEX IF NOT EXISTS idx_library_source_key ON library_entries(source_key);

CREATE TABLE IF NOT EXISTS artifacts (
    id TEXT PRIMARY KEY,
    library_entry_id TEXT NOT NULL REFERENCES library_entries(id) ON DELETE CASCADE,
    task_id TEXT NOT NULL,
    root_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    relative_path TEXT NOT NULL,
    size_bytes INTEGER NOT NULL,
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_artifacts_entry ON artifacts(library_entry_id);

CREATE VIRTUAL TABLE IF NOT EXISTS library_fts USING fts5(title, uploader, source_url);

CREATE TABLE IF NOT EXISTS download_history (
    source_key TEXT PRIMARY KEY,
    entry_id TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS profiles (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    is_default INTEGER NOT NULL,
    json TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS output_roots (
    id TEXT PRIMARY KEY,
    path TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS toolchain_sets (
    set_id TEXT PRIMARY KEY,
    manifest_json TEXT NOT NULL,
    installed_at TEXT NOT NULL,
    active INTEGER NOT NULL,
    health TEXT NOT NULL,
    components_json TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS finalize_plans (
    task_id TEXT PRIMARY KEY,
    entry_json TEXT NOT NULL,
    moves_json TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS cookie_jars (
    id TEXT PRIMARY KEY,
    source_json TEXT NOT NULL,
    domains_json TEXT NOT NULL,
    cookie_count INTEGER NOT NULL,
    collected_at TEXT NOT NULL,
    expires_at TEXT
);

PRAGMA user_version = {SCHEMA_VERSION};
"#
            ))
            .map_err(|error| StoreError::Database(error.to_string()))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_database_from_another_schema_is_kept_as_a_backup() {
        let directory =
            std::env::temp_dir().join(format!("watermelon-db-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&directory).expect("temp dir");
        let path = directory.join("watermelon.db");
        {
            let connection = Connection::open(&path).expect("old database");
            connection
                .execute_batch("PRAGMA user_version = 3;")
                .expect("version");
        }

        let database = Database::open(&path).expect("open");
        let version: i64 = database
            .lock()
            .expect("lock")
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .expect("version");
        assert_eq!(version, SCHEMA_VERSION);
        assert!(path.with_extension("db.bak-3").exists());
        drop(database);
        let _ = std::fs::remove_dir_all(&directory);
    }
}
