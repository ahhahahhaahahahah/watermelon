//! SQLite implementations of the store ports.
//!
//! Every write is a transaction. Reads and writes share one connection behind a
//! mutex, which keeps the scheduler's atomic task pickup correct without an
//! async database layer.

use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use rusqlite::{params, params_from_iter, Connection, OptionalExtension, Row};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use watermelon_domain::{
    AppSettings, Artifact, ArtifactKind, CookieJar, CookieJarId, CookieJarSource, DownloadOptions,
    EngineId, ErrorInfo, Job, JobId, JobManifest, JobSource, JobState, LibraryEntry,
    LibraryEntryId, NamingTemplates, OutputRoot, OutputRootId, Profile, ProfileId,
    SafeRelativePath, Task, TaskId, TaskState, ToolchainRecord,
};
use watermelon_ports::{
    CookieStore, FinalizeMove, FinalizePlan, FinalizeStore, JobStore, LibraryStore,
    MaterializationCursor, OutputRootStore, ProfileStore, SettingsStore, StoreError, TaskStore,
    ToolchainStore,
};

use crate::db::Database;

const JOB_COLUMNS: &str = "id, source_json, engine_id, toolchain_set_id, profile_id, output_root_id, title, state, options_json, manifest_total, materialized_count, created_at, updated_at, error_code, error_message, naming_json";

const TASK_COLUMNS: &str = "id, job_id, idx, source_id, url, playlist_url, playlist_index, title, uploader, host, state, attempts, error_code, error_message, created_at, updated_at, started_at, finished_at";

fn db_error(error: rusqlite::Error) -> StoreError {
    StoreError::Database(error.to_string())
}

fn serialization_error(error: impl std::fmt::Display) -> StoreError {
    StoreError::Serialization(error.to_string())
}

fn conversion_error(message: String) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(
        0,
        rusqlite::types::Type::Text,
        Box::new(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            message,
        )),
    )
}

fn parse_time(raw: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(raw)
        .map(|value| value.with_timezone(&Utc))
        .unwrap_or_else(|_| Utc::now())
}

fn parse_optional_time(raw: Option<String>) -> Option<DateTime<Utc>> {
    raw.map(|value| parse_time(&value))
}

fn serialize<T: Serialize>(value: &T) -> Result<String, StoreError> {
    serde_json::to_string(value).map_err(serialization_error)
}

fn deserialize<T: DeserializeOwned>(raw: &str) -> Result<T, StoreError> {
    serde_json::from_str(raw).map_err(serialization_error)
}

fn encode_manifest(manifest: &JobManifest) -> Result<Vec<u8>, StoreError> {
    let manifest_json = serialize(manifest)?;
    zstd::encode_all(manifest_json.as_bytes(), 3)
        .map_err(|error| StoreError::Database(error.to_string()))
}

fn parse_id<T: std::str::FromStr>(raw: String) -> Result<T, rusqlite::Error>
where
    T::Err: std::fmt::Display,
{
    raw.parse::<T>()
        .map_err(|error: T::Err| conversion_error(error.to_string()))
}

fn parse_optional_id<T: std::str::FromStr>(
    raw: Option<String>,
) -> Result<Option<T>, rusqlite::Error>
where
    T::Err: std::fmt::Display,
{
    match raw {
        Some(value) => Ok(Some(parse_id(value)?)),
        None => Ok(None),
    }
}

fn job_from_row(row: &Row<'_>) -> rusqlite::Result<Job> {
    let source_json: String = row.get(1)?;
    let source: JobSource =
        serde_json::from_str(&source_json).map_err(|error| conversion_error(error.to_string()))?;
    let options_json: String = row.get(8)?;
    let options: DownloadOptions =
        serde_json::from_str(&options_json).map_err(|error| conversion_error(error.to_string()))?;
    let naming_json: String = row.get(15)?;
    let naming: NamingTemplates =
        serde_json::from_str(&naming_json).map_err(|error| conversion_error(error.to_string()))?;
    let state_raw: String = row.get(7)?;
    let state = JobState::parse(&state_raw)
        .ok_or_else(|| conversion_error(format!("unknown job state `{state_raw}`")))?;
    let error = match (
        row.get::<_, Option<String>>(13)?,
        row.get::<_, Option<String>>(14)?,
    ) {
        (Some(code), Some(message)) => Some(ErrorInfo { code, message }),
        _ => None,
    };
    Ok(Job {
        id: parse_id(row.get(0)?)?,
        source,
        engine_id: EngineId::new(row.get::<_, String>(2)?),
        toolchain_set_id: parse_optional_id(row.get(3)?)?,
        profile_id: parse_optional_id(row.get(4)?)?,
        output_root_id: parse_optional_id(row.get(5)?)?,
        title: row.get(6)?,
        state,
        options,
        naming,
        manifest_total: row.get::<_, i64>(9)? as u64,
        materialized_count: row.get::<_, i64>(10)? as u32,
        created_at: parse_time(&row.get::<_, String>(11)?),
        updated_at: parse_time(&row.get::<_, String>(12)?),
        error,
    })
}

fn task_from_row(row: &Row<'_>) -> rusqlite::Result<Task> {
    let state_raw: String = row.get(10)?;
    let state = TaskState::parse(&state_raw)
        .ok_or_else(|| conversion_error(format!("unknown task state `{state_raw}`")))?;
    let error = match (
        row.get::<_, Option<String>>(12)?,
        row.get::<_, Option<String>>(13)?,
    ) {
        (Some(code), Some(message)) => Some(ErrorInfo { code, message }),
        _ => None,
    };
    Ok(Task {
        id: parse_id(row.get(0)?)?,
        job_id: parse_id(row.get(1)?)?,
        index: row.get::<_, i64>(2)? as u32,
        source_id: row.get(3)?,
        url: row.get(4)?,
        playlist_url: row.get(5)?,
        playlist_index: row.get::<_, Option<i64>>(6)?.map(|value| value as u32),
        title: row.get(7)?,
        uploader: row.get(8)?,
        host: row.get(9)?,
        state,
        attempts: row.get::<_, i64>(11)? as u32,
        error,
        created_at: parse_time(&row.get::<_, String>(14)?),
        updated_at: parse_time(&row.get::<_, String>(15)?),
        started_at: parse_optional_time(row.get(16)?),
        finished_at: parse_optional_time(row.get(17)?),
    })
}

fn state_placeholders(count: usize, offset: usize) -> String {
    (0..count)
        .map(|index| format!("?{}", index + offset))
        .collect::<Vec<_>>()
        .join(",")
}

/// Writes task rows inside an existing transaction.
///
/// The insert and the job cursor advance share one transaction, so a crash can
/// never leave the cursor behind the rows it describes.
fn insert_task_rows(
    transaction: &rusqlite::Transaction<'_>,
    tasks: &[Task],
) -> Result<(), StoreError> {
    for task in tasks {
        transaction
            .execute(
                "INSERT INTO tasks (id, job_id, idx, source_id, url, playlist_url, playlist_index, title, uploader, host, state, attempts, error_code, error_message, created_at, updated_at, started_at, finished_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18)",
                params![
                    task.id.to_string(),
                    task.job_id.to_string(),
                    task.index as i64,
                    task.source_id,
                    task.url,
                    task.playlist_url,
                    task.playlist_index.map(|value| value as i64),
                    task.title,
                    task.uploader,
                    task.host,
                    task.state.as_str(),
                    task.attempts as i64,
                    task.error.as_ref().map(|error| error.code.clone()),
                    task.error.as_ref().map(|error| error.message.clone()),
                    task.created_at.to_rfc3339(),
                    task.updated_at.to_rfc3339(),
                    task.started_at.map(|value| value.to_rfc3339()),
                    task.finished_at.map(|value| value.to_rfc3339()),
                ],
            )
            .map_err(db_error)?;
    }
    Ok(())
}

pub struct SqliteStore {
    db: Arc<Database>,
}

impl SqliteStore {
    pub fn new(db: Arc<Database>) -> Self {
        Self { db }
    }
}

#[async_trait]
impl JobStore for SqliteStore {
    async fn insert_job(&self, job: &Job, manifest: &JobManifest) -> Result<(), StoreError> {
        self.insert_job_with_request(job, manifest, None).await
    }

    async fn insert_job_with_request(
        &self,
        job: &Job,
        manifest: &JobManifest,
        request_id: Option<&str>,
    ) -> Result<(), StoreError> {
        let source_json = serialize(&job.source)?;
        let options_json = serialize(&job.options)?;
        let naming_json = serialize(&job.naming)?;
        let payload = encode_manifest(manifest)?;
        let mut connection = self.db.lock()?;
        let transaction = connection.transaction().map_err(db_error)?;
        transaction
            .execute(
                "INSERT INTO jobs (id, source_json, engine_id, toolchain_set_id, profile_id, output_root_id, title, state, options_json, manifest_total, materialized_count, created_at, updated_at, error_code, error_message, naming_json) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16)",
                params![
                    job.id.to_string(),
                    source_json,
                    job.engine_id.as_str(),
                    job.toolchain_set_id.map(|value| value.to_string()),
                    job.profile_id.map(|value| value.to_string()),
                    job.output_root_id.map(|value| value.to_string()),
                    job.title.clone(),
                    job.state.as_str(),
                    options_json,
                    job.manifest_total as i64,
                    job.materialized_count as i64,
                    job.created_at.to_rfc3339(),
                    job.updated_at.to_rfc3339(),
                    job.error.as_ref().map(|error| error.code.clone()),
                    job.error.as_ref().map(|error| error.message.clone()),
                    naming_json,
                ],
            )
            .map_err(db_error)?;
        transaction
            .execute(
                "INSERT INTO job_manifests (job_id, payload) VALUES (?1, ?2)",
                params![job.id.to_string(), payload],
            )
            .map_err(db_error)?;
        if let Some(request_id) = request_id.filter(|value| !value.is_empty()) {
            transaction
                .execute(
                    "INSERT INTO job_requests (request_id, job_id) VALUES (?1, ?2)",
                    params![request_id, job.id.to_string()],
                )
                .map_err(db_error)?;
        }
        transaction.commit().map_err(db_error)
    }

    async fn find_job_by_request(&self, request_id: &str) -> Result<Option<Job>, StoreError> {
        let connection = self.db.lock()?;
        let raw: Option<String> = connection
            .query_row(
                "SELECT job_id FROM job_requests WHERE request_id = ?1",
                params![request_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(db_error)?;
        let Some(raw) = raw else {
            return Ok(None);
        };
        let id = raw.parse::<JobId>().map_err(|error| {
            StoreError::Database(format!("invalid job id in job_requests: {error}"))
        })?;
        let sql = format!("SELECT {JOB_COLUMNS} FROM jobs WHERE id = ?1");
        connection
            .query_row(&sql, params![id.to_string()], job_from_row)
            .optional()
            .map_err(db_error)
    }

    async fn complete_probe(
        &self,
        job: &Job,
        manifest: &JobManifest,
    ) -> Result<bool, StoreError> {
        let payload = encode_manifest(manifest)?;
        let mut connection = self.db.lock()?;
        let transaction = connection.transaction().map_err(db_error)?;
        let changed = transaction
            .execute(
                "UPDATE jobs SET state = ?2, title = ?3, manifest_total = ?4, materialized_count = 0, updated_at = ?5, error_code = NULL, error_message = NULL WHERE id = ?1 AND state = 'probing'",
                params![
                    job.id.to_string(),
                    job.state.as_str(),
                    job.title.clone(),
                    job.manifest_total as i64,
                    job.updated_at.to_rfc3339(),
                ],
            )
            .map_err(db_error)?;
        if changed == 0 {
            return Ok(false);
        }
        transaction
            .execute(
                "INSERT INTO job_manifests (job_id, payload) VALUES (?1, ?2) ON CONFLICT(job_id) DO UPDATE SET payload = excluded.payload",
                params![job.id.to_string(), payload],
            )
            .map_err(db_error)?;
        transaction.commit().map_err(db_error)?;
        Ok(true)
    }

    async fn fail_probe(&self, job: &Job) -> Result<bool, StoreError> {
        let connection = self.db.lock()?;
        let changed = connection
            .execute(
                "UPDATE jobs SET state = ?2, updated_at = ?3, error_code = ?4, error_message = ?5 WHERE id = ?1 AND state = 'probing'",
                params![
                    job.id.to_string(),
                    job.state.as_str(),
                    job.updated_at.to_rfc3339(),
                    job.error.as_ref().map(|error| error.code.clone()),
                    job.error.as_ref().map(|error| error.message.clone()),
                ],
            )
            .map_err(db_error)?;
        Ok(changed > 0)
    }

    async fn probing_jobs(&self) -> Result<Vec<Job>, StoreError> {
        let connection = self.db.lock()?;
        let sql = format!(
            "SELECT {JOB_COLUMNS} FROM jobs WHERE state = 'probing' ORDER BY created_at ASC"
        );
        let mut statement = connection.prepare(&sql).map_err(db_error)?;
        let rows = statement.query_map([], job_from_row).map_err(db_error)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db_error)
    }

    async fn update_job(&self, job: &Job) -> Result<(), StoreError> {
        let options_json = serialize(&job.options)?;
        let naming_json = serialize(&job.naming)?;
        let connection = self.db.lock()?;
        connection
            .execute(
                "UPDATE jobs SET state = ?2, updated_at = ?3, materialized_count = ?4, error_code = ?5, error_message = ?6, title = ?7, options_json = ?8, naming_json = ?9 WHERE id = ?1",
                params![
                    job.id.to_string(),
                    job.state.as_str(),
                    job.updated_at.to_rfc3339(),
                    job.materialized_count as i64,
                    job.error.as_ref().map(|error| error.code.clone()),
                    job.error.as_ref().map(|error| error.message.clone()),
                    job.title,
                    options_json,
                    naming_json,
                ],
            )
            .map_err(db_error)?;
        Ok(())
    }

    async fn get_job(&self, id: JobId) -> Result<Option<Job>, StoreError> {
        let connection = self.db.lock()?;
        let sql = format!("SELECT {JOB_COLUMNS} FROM jobs WHERE id = ?1");
        connection
            .query_row(&sql, params![id.to_string()], job_from_row)
            .optional()
            .map_err(db_error)
    }

    async fn list_jobs(&self, limit: u32) -> Result<Vec<Job>, StoreError> {
        let connection = self.db.lock()?;
        let sql = format!("SELECT {JOB_COLUMNS} FROM jobs ORDER BY created_at DESC LIMIT ?1");
        let mut statement = connection.prepare(&sql).map_err(db_error)?;
        let rows = statement
            .query_map(params![limit as i64], job_from_row)
            .map_err(db_error)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db_error)
    }

    async fn load_manifest(&self, id: JobId) -> Result<Option<JobManifest>, StoreError> {
        let connection = self.db.lock()?;
        let payload: Option<Vec<u8>> = connection
            .query_row(
                "SELECT payload FROM job_manifests WHERE job_id = ?1",
                params![id.to_string()],
                |row| row.get(0),
            )
            .optional()
            .map_err(db_error)?;
        let Some(payload) = payload else {
            return Ok(None);
        };
        let raw = zstd::decode_all(payload.as_slice())
            .map_err(|error| StoreError::Database(error.to_string()))?;
        let text = String::from_utf8(raw).map_err(serialization_error)?;
        deserialize(&text).map(Some)
    }

    async fn jobs_for_materialization(&self) -> Result<Vec<MaterializationCursor>, StoreError> {
        let connection = self.db.lock()?;
        let mut statement = connection
            .prepare(
                "SELECT id, materialized_count, manifest_total FROM jobs WHERE state IN ('queued','running') AND materialized_count < manifest_total ORDER BY created_at",
            )
            .map_err(db_error)?;
        let rows = statement
            .query_map([], |row| {
                Ok(MaterializationCursor {
                    job_id: parse_id(row.get(0)?)?,
                    materialized: row.get::<_, i64>(1)? as u32,
                    total: row.get::<_, i64>(2)? as u64,
                })
            })
            .map_err(db_error)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db_error)
    }

    async fn delete_job(&self, id: JobId) -> Result<(), StoreError> {
        let mut connection = self.db.lock()?;
        let transaction = connection.transaction().map_err(db_error)?;
        transaction
            .execute(
                "DELETE FROM finalize_plans WHERE task_id IN (SELECT id FROM tasks WHERE job_id = ?1)",
                params![id.to_string()],
            )
            .map_err(db_error)?;
        transaction
            .execute(
                "DELETE FROM job_manifests WHERE job_id = ?1",
                params![id.to_string()],
            )
            .map_err(db_error)?;
        transaction
            .execute("DELETE FROM jobs WHERE id = ?1", params![id.to_string()])
            .map_err(db_error)?;
        transaction.commit().map_err(db_error)
    }

    async fn count_tasks(&self, job: JobId, states: &[TaskState]) -> Result<u64, StoreError> {
        let connection = self.db.lock()?;
        if states.is_empty() {
            let count: i64 = connection
                .query_row(
                    "SELECT COUNT(*) FROM tasks WHERE job_id = ?1",
                    params![job.to_string()],
                    |row| row.get(0),
                )
                .map_err(db_error)?;
            return Ok(count as u64);
        }
        let placeholders = state_placeholders(states.len(), 2);
        let sql =
            format!("SELECT COUNT(*) FROM tasks WHERE job_id = ?1 AND state IN ({placeholders})");
        let mut values: Vec<String> = vec![job.to_string()];
        values.extend(states.iter().map(|state| state.as_str().to_string()));
        let count: i64 = connection
            .query_row(&sql, params_from_iter(values), |row| row.get(0))
            .map_err(db_error)?;
        Ok(count as u64)
    }
}

#[async_trait]
impl TaskStore for SqliteStore {
    async fn insert_tasks(&self, tasks: &[Task]) -> Result<(), StoreError> {
        if tasks.is_empty() {
            return Ok(());
        }
        let mut connection = self.db.lock()?;
        let transaction = connection.transaction().map_err(db_error)?;
        insert_task_rows(&transaction, tasks)?;
        transaction.commit().map_err(db_error)
    }

    async fn insert_tasks_with_progress(
        &self,
        job: JobId,
        tasks: &[Task],
        materialized: u32,
    ) -> Result<(), StoreError> {
        if tasks.is_empty() {
            return Ok(());
        }
        let mut connection = self.db.lock()?;
        let transaction = connection.transaction().map_err(db_error)?;
        insert_task_rows(&transaction, tasks)?;
        transaction
            .execute(
                "UPDATE jobs SET materialized_count = ?2 WHERE id = ?1",
                params![job.to_string(), materialized as i64],
            )
            .map_err(db_error)?;
        transaction.commit().map_err(db_error)
    }

    async fn update_task(&self, task: &Task) -> Result<(), StoreError> {
        let connection = self.db.lock()?;
        connection
            .execute(
                "UPDATE tasks SET state = ?2, attempts = ?3, error_code = ?4, error_message = ?5, updated_at = ?6, started_at = ?7, finished_at = ?8 WHERE id = ?1",
                params![
                    task.id.to_string(),
                    task.state.as_str(),
                    task.attempts as i64,
                    task.error.as_ref().map(|error| error.code.clone()),
                    task.error.as_ref().map(|error| error.message.clone()),
                    task.updated_at.to_rfc3339(),
                    task.started_at.map(|value| value.to_rfc3339()),
                    task.finished_at.map(|value| value.to_rfc3339()),
                ],
            )
            .map_err(db_error)?;
        Ok(())
    }

    async fn get_task(&self, id: TaskId) -> Result<Option<Task>, StoreError> {
        let connection = self.db.lock()?;
        let sql = format!("SELECT {TASK_COLUMNS} FROM tasks WHERE id = ?1");
        connection
            .query_row(&sql, params![id.to_string()], task_from_row)
            .optional()
            .map_err(db_error)
    }

    async fn list_tasks(
        &self,
        job: JobId,
        offset: u32,
        limit: u32,
    ) -> Result<Vec<Task>, StoreError> {
        let connection = self.db.lock()?;
        let sql = format!(
            "SELECT {TASK_COLUMNS} FROM tasks WHERE job_id = ?1 ORDER BY idx LIMIT ?2 OFFSET ?3"
        );
        let mut statement = connection.prepare(&sql).map_err(db_error)?;
        let rows = statement
            .query_map(
                params![job.to_string(), limit as i64, offset as i64],
                task_from_row,
            )
            .map_err(db_error)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db_error)
    }

    async fn recent_tasks(&self, limit: u32) -> Result<Vec<Task>, StoreError> {
        let connection = self.db.lock()?;
        // Tasks of one job are materialized in bounded batches, so their own
        // creation timestamps can differ. The job creation time orders jobs and
        // the item index keeps every playlist in its original order.
        let sql = format!(
            "SELECT {TASK_COLUMNS} FROM tasks ORDER BY (SELECT created_at FROM jobs WHERE jobs.id = tasks.job_id) DESC, tasks.job_id DESC, tasks.idx ASC LIMIT ?1"
        );
        let mut statement = connection.prepare(&sql).map_err(db_error)?;
        let rows = statement
            .query_map(params![limit as i64], task_from_row)
            .map_err(db_error)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db_error)
    }

    async fn delete_task(&self, id: TaskId) -> Result<(), StoreError> {
        let mut connection = self.db.lock()?;
        let transaction = connection.transaction().map_err(db_error)?;
        transaction
            .execute(
                "DELETE FROM finalize_plans WHERE task_id = ?1",
                params![id.to_string()],
            )
            .map_err(db_error)?;
        transaction
            .execute("DELETE FROM tasks WHERE id = ?1", params![id.to_string()])
            .map_err(db_error)?;
        transaction.commit().map_err(db_error)
    }

    async fn pending_tasks(&self) -> Result<Vec<Task>, StoreError> {
        let connection = self.db.lock()?;
        let sql =
            format!("SELECT {TASK_COLUMNS} FROM tasks WHERE state = 'pending' ORDER BY created_at");
        let mut statement = connection.prepare(&sql).map_err(db_error)?;
        let rows = statement.query_map([], task_from_row).map_err(db_error)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db_error)
    }

    async fn tasks_in_states(
        &self,
        job: JobId,
        states: &[TaskState],
    ) -> Result<Vec<Task>, StoreError> {
        if states.is_empty() {
            return Ok(Vec::new());
        }
        let connection = self.db.lock()?;
        let placeholders = state_placeholders(states.len(), 2);
        let sql = format!(
            "SELECT {TASK_COLUMNS} FROM tasks WHERE job_id = ?1 AND state IN ({placeholders}) ORDER BY idx"
        );
        let mut values: Vec<String> = vec![job.to_string()];
        values.extend(states.iter().map(|state| state.as_str().to_string()));
        let mut statement = connection.prepare(&sql).map_err(db_error)?;
        let rows = statement
            .query_map(params_from_iter(values), task_from_row)
            .map_err(db_error)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db_error)
    }

    async fn reset_interrupted(&self) -> Result<u64, StoreError> {
        let mut connection = self.db.lock()?;
        let transaction = connection.transaction().map_err(db_error)?;
        let tasks = transaction
            .execute(
                "UPDATE tasks SET state = 'interrupted' WHERE state IN ('running','finalizing','canceling')",
                [],
            )
            .map_err(db_error)?;
        transaction
            .execute(
                "UPDATE jobs SET state = 'interrupted' WHERE state = 'running'",
                [],
            )
            .map_err(db_error)?;
        transaction.commit().map_err(db_error)?;
        Ok(tasks as u64)
    }

    async fn count_in_states(&self, job: JobId, states: &[TaskState]) -> Result<u64, StoreError> {
        if states.is_empty() {
            return Ok(0);
        }
        let connection = self.db.lock()?;
        let placeholders = state_placeholders(states.len(), 2);
        let sql =
            format!("SELECT COUNT(*) FROM tasks WHERE job_id = ?1 AND state IN ({placeholders})");
        let mut values: Vec<String> = vec![job.to_string()];
        values.extend(states.iter().map(|state| state.as_str().to_string()));
        let count: i64 = connection
            .query_row(&sql, params_from_iter(values), |row| row.get(0))
            .map_err(db_error)?;
        Ok(count as u64)
    }

    async fn finished_task_states(&self) -> Result<Vec<(TaskId, JobId, bool)>, StoreError> {
        let connection = self.db.lock()?;
        let mut statement = connection
            .prepare(
                "SELECT id, job_id, state FROM tasks WHERE state IN ('completed','skipped','failed')",
            )
            .map_err(db_error)?;
        let rows = statement
            .query_map([], |row| {
                let task: TaskId = parse_id(row.get(0)?)?;
                let job: JobId = parse_id(row.get(1)?)?;
                let state: String = row.get(2)?;
                Ok((task, job, state == "failed"))
            })
            .map_err(db_error)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db_error)
    }
}

fn load_entry(connection: &Connection, id: &str) -> Result<Option<LibraryEntry>, StoreError> {
    let entry = connection
        .query_row(
            "SELECT id, task_id, source_url, source_key, engine_id, title, uploader, duration_seconds, thumbnail, created_at FROM library_entries WHERE id = ?1",
            params![id],
            |row| {
                let thumbnail_raw: Option<String> = row.get(8)?;
                let thumbnail = match thumbnail_raw {
                    Some(value) => Some(
                        SafeRelativePath::new(value)
                            .map_err(|error| conversion_error(error.to_string()))?,
                    ),
                    None => None,
                };
                Ok(LibraryEntry {
                    id: parse_id(row.get(0)?)?,
                    task_id: parse_id(row.get(1)?)?,
                    source_url: row.get(2)?,
                    source_key: row.get(3)?,
                    engine_id: EngineId::new(row.get::<_, String>(4)?),
                    title: row.get(5)?,
                    uploader: row.get(6)?,
                    duration_seconds: row.get::<_, Option<i64>>(7)?.map(|value| value as u64),
                    thumbnail,
                    created_at: parse_time(&row.get::<_, String>(9)?),
                    artifacts: Vec::new(),
                })
            },
        )
        .optional()
        .map_err(db_error)?;

    let Some(mut entry) = entry else {
        return Ok(None);
    };

    let mut statement = connection
        .prepare(
            "SELECT id, library_entry_id, task_id, root_id, kind, relative_path, size_bytes, created_at FROM artifacts WHERE library_entry_id = ?1 ORDER BY rowid",
        )
        .map_err(db_error)?;
    let rows = statement
        .query_map(params![id], |row| {
            let kind_raw: String = row.get(4)?;
            let kind = ArtifactKind::parse(&kind_raw)
                .ok_or_else(|| conversion_error(format!("unknown artifact kind `{kind_raw}`")))?;
            Ok(Artifact {
                id: parse_id(row.get(0)?)?,
                library_entry_id: parse_id(row.get(1)?)?,
                task_id: parse_id(row.get(2)?)?,
                root_id: parse_id(row.get(3)?)?,
                kind,
                relative_path: SafeRelativePath::new(row.get::<_, String>(5)?)
                    .map_err(|error| conversion_error(error.to_string()))?,
                size_bytes: row.get::<_, i64>(6)? as u64,
                created_at: parse_time(&row.get::<_, String>(7)?),
            })
        })
        .map_err(db_error)?;
    entry.artifacts = rows
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(db_error)?;
    Ok(Some(entry))
}

#[async_trait]
impl LibraryStore for SqliteStore {
    async fn insert_entry(&self, entry: &LibraryEntry) -> Result<(), StoreError> {
        let mut connection = self.db.lock()?;
        let transaction = connection.transaction().map_err(db_error)?;
        transaction
            .execute(
                "INSERT INTO library_entries (id, task_id, source_url, source_key, engine_id, title, uploader, duration_seconds, thumbnail, created_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
                params![
                    entry.id.to_string(),
                    entry.task_id.to_string(),
                    entry.source_url,
                    entry.source_key,
                    entry.engine_id.as_str(),
                    entry.title,
                    entry.uploader,
                    entry.duration_seconds.map(|value| value as i64),
                    entry.thumbnail.as_ref().map(|value| value.as_str()),
                    entry.created_at.to_rfc3339(),
                ],
            )
            .map_err(db_error)?;
        for artifact in &entry.artifacts {
            transaction
                .execute(
                    "INSERT INTO artifacts (id, library_entry_id, task_id, root_id, kind, relative_path, size_bytes, created_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
                    params![
                        artifact.id.to_string(),
                        entry.id.to_string(),
                        artifact.task_id.to_string(),
                        artifact.root_id.to_string(),
                        artifact.kind.as_str(),
                        artifact.relative_path.as_str(),
                        artifact.size_bytes as i64,
                        artifact.created_at.to_rfc3339(),
                    ],
                )
                .map_err(db_error)?;
        }
        let rowid: i64 = transaction
            .query_row(
                "SELECT rowid FROM library_entries WHERE id = ?1",
                params![entry.id.to_string()],
                |row| row.get(0),
            )
            .map_err(db_error)?;
        transaction
            .execute(
                "INSERT INTO library_fts (rowid, title, uploader, source_url) VALUES (?1,?2,?3,?4)",
                params![
                    rowid,
                    entry.title,
                    entry.uploader.clone().unwrap_or_default(),
                    entry.source_url
                ],
            )
            .map_err(db_error)?;
        transaction.commit().map_err(db_error)
    }

    async fn search(
        &self,
        query: &str,
        offset: u32,
        limit: u32,
    ) -> Result<Vec<LibraryEntry>, StoreError> {
        let tokens: Vec<String> = query
            .split(|character: char| !character.is_alphanumeric())
            .filter(|token| !token.is_empty())
            .map(|token| format!("\"{token}\"*"))
            .collect();
        if tokens.is_empty() {
            return self.recent(limit).await;
        }
        let expression = tokens.join(" ");
        let connection = self.db.lock()?;
        let mut statement = connection
            .prepare(
                "SELECT e.id FROM library_entries e JOIN library_fts f ON f.rowid = e.rowid WHERE library_fts MATCH ?1 ORDER BY rank LIMIT ?2 OFFSET ?3",
            )
            .map_err(db_error)?;
        let ids = statement
            .query_map(params![expression, limit as i64, offset as i64], |row| {
                row.get::<_, String>(0)
            })
            .map_err(db_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(db_error)?;

        let mut entries = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(entry) = load_entry(&connection, &id)? {
                entries.push(entry);
            }
        }
        Ok(entries)
    }

    async fn recent(&self, limit: u32) -> Result<Vec<LibraryEntry>, StoreError> {
        let connection = self.db.lock()?;
        let mut statement = connection
            .prepare("SELECT id FROM library_entries ORDER BY created_at DESC LIMIT ?1")
            .map_err(db_error)?;
        let ids = statement
            .query_map(params![limit as i64], |row| row.get::<_, String>(0))
            .map_err(db_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(db_error)?;
        let mut entries = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(entry) = load_entry(&connection, &id)? {
                entries.push(entry);
            }
        }
        Ok(entries)
    }

    async fn entries_for_tasks(&self, tasks: &[TaskId]) -> Result<Vec<LibraryEntry>, StoreError> {
        if tasks.is_empty() {
            return Ok(Vec::new());
        }
        let connection = self.db.lock()?;
        let placeholders = (0..tasks.len())
            .map(|index| format!("?{}", index + 1))
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!(
            "SELECT id FROM library_entries WHERE task_id IN ({placeholders}) ORDER BY created_at DESC"
        );
        let values: Vec<String> = tasks.iter().map(|task| task.to_string()).collect();
        let mut statement = connection.prepare(&sql).map_err(db_error)?;
        let ids = statement
            .query_map(params_from_iter(values), |row| row.get::<_, String>(0))
            .map_err(db_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(db_error)?;
        let mut entries = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(entry) = load_entry(&connection, &id)? {
                entries.push(entry);
            }
        }
        Ok(entries)
    }

    async fn get(&self, id: LibraryEntryId) -> Result<Option<LibraryEntry>, StoreError> {
        let connection = self.db.lock()?;
        load_entry(&connection, &id.to_string())
    }

    async fn delete(&self, id: LibraryEntryId) -> Result<(), StoreError> {
        let mut connection = self.db.lock()?;
        let transaction = connection.transaction().map_err(db_error)?;
        let rowid: Option<i64> = transaction
            .query_row(
                "SELECT rowid FROM library_entries WHERE id = ?1",
                params![id.to_string()],
                |row| row.get(0),
            )
            .optional()
            .map_err(db_error)?;
        if let Some(rowid) = rowid {
            transaction
                .execute("DELETE FROM library_fts WHERE rowid = ?1", params![rowid])
                .map_err(db_error)?;
        }
        transaction
            .execute(
                "DELETE FROM download_history WHERE entry_id = ?1",
                params![id.to_string()],
            )
            .map_err(db_error)?;
        transaction
            .execute(
                "DELETE FROM library_entries WHERE id = ?1",
                params![id.to_string()],
            )
            .map_err(db_error)?;
        transaction.commit().map_err(db_error)
    }

    async fn history(&self, source_key: &str) -> Result<Option<LibraryEntryId>, StoreError> {
        let connection = self.db.lock()?;
        let raw: Option<String> = connection
            .query_row(
                "SELECT entry_id FROM download_history WHERE source_key = ?1",
                params![source_key],
                |row| row.get(0),
            )
            .optional()
            .map_err(db_error)?;
        Ok(raw.and_then(|value| value.parse().ok()))
    }

    async fn record_history(&self, source_key: &str, id: LibraryEntryId) -> Result<(), StoreError> {
        let connection = self.db.lock()?;
        connection
            .execute(
                "INSERT INTO download_history (source_key, entry_id) VALUES (?1, ?2) ON CONFLICT(source_key) DO UPDATE SET entry_id = excluded.entry_id",
                params![source_key, id.to_string()],
            )
            .map_err(db_error)?;
        Ok(())
    }

    async fn sizes_for_tasks(
        &self,
        tasks: &[TaskId],
    ) -> Result<std::collections::HashMap<TaskId, u64>, StoreError> {
        let mut result = std::collections::HashMap::new();
        if tasks.is_empty() {
            return Ok(result);
        }
        let connection = self.db.lock()?;
        let placeholders = (0..tasks.len())
            .map(|index| format!("?{}", index + 1))
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!(
            "SELECT task_id, SUM(size_bytes) FROM artifacts WHERE task_id IN ({placeholders}) GROUP BY task_id"
        );
        let values: Vec<String> = tasks.iter().map(|task| task.to_string()).collect();
        let mut statement = connection.prepare(&sql).map_err(db_error)?;
        let rows = statement
            .query_map(params_from_iter(values), |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)? as u64))
            })
            .map_err(db_error)?;
        for row in rows {
            let (task, size) = row.map_err(db_error)?;
            if let Ok(task) = task.parse::<TaskId>() {
                result.insert(task, size);
            }
        }
        Ok(result)
    }
}

fn cookie_jar_from_row(row: &Row<'_>) -> rusqlite::Result<CookieJar> {
    let source_json: String = row.get(1)?;
    let source: CookieJarSource =
        serde_json::from_str(&source_json).map_err(|error| conversion_error(error.to_string()))?;
    let domains_json: String = row.get(2)?;
    let domains: Vec<String> =
        serde_json::from_str(&domains_json).map_err(|error| conversion_error(error.to_string()))?;
    Ok(CookieJar {
        id: parse_id(row.get(0)?)?,
        source,
        domains,
        cookie_count: row.get::<_, i64>(3)? as u32,
        collected_at: parse_time(&row.get::<_, String>(4)?),
        expires_at: parse_optional_time(row.get(5)?),
    })
}

#[async_trait]
impl CookieStore for SqliteStore {
    async fn upsert(&self, jar: &CookieJar) -> Result<(), StoreError> {
        let source_json = serialize(&jar.source)?;
        let domains_json = serialize(&jar.domains)?;
        let connection = self.db.lock()?;
        connection
            .execute(
                "INSERT INTO cookie_jars (id, source_json, domains_json, cookie_count, collected_at, expires_at) VALUES (?1,?2,?3,?4,?5,?6) ON CONFLICT(id) DO UPDATE SET source_json = excluded.source_json, domains_json = excluded.domains_json, cookie_count = excluded.cookie_count, collected_at = excluded.collected_at, expires_at = excluded.expires_at",
                params![
                    jar.id.to_string(),
                    source_json,
                    domains_json,
                    jar.cookie_count as i64,
                    jar.collected_at.to_rfc3339(),
                    jar.expires_at.map(|value| value.to_rfc3339()),
                ],
            )
            .map_err(db_error)?;
        Ok(())
    }

    async fn get(&self, id: CookieJarId) -> Result<Option<CookieJar>, StoreError> {
        let connection = self.db.lock()?;
        connection
            .query_row(
                "SELECT id, source_json, domains_json, cookie_count, collected_at, expires_at FROM cookie_jars WHERE id = ?1",
                params![id.to_string()],
                cookie_jar_from_row,
            )
            .optional()
            .map_err(db_error)
    }

    async fn list(&self) -> Result<Vec<CookieJar>, StoreError> {
        let connection = self.db.lock()?;
        let mut statement = connection
            .prepare(
                "SELECT id, source_json, domains_json, cookie_count, collected_at, expires_at FROM cookie_jars ORDER BY collected_at DESC",
            )
            .map_err(db_error)?;
        let rows = statement
            .query_map([], cookie_jar_from_row)
            .map_err(db_error)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db_error)
    }

    async fn delete(&self, id: CookieJarId) -> Result<(), StoreError> {
        let connection = self.db.lock()?;
        connection
            .execute(
                "DELETE FROM cookie_jars WHERE id = ?1",
                params![id.to_string()],
            )
            .map_err(db_error)?;
        Ok(())
    }
}

#[async_trait]
impl ProfileStore for SqliteStore {
    async fn list(&self) -> Result<Vec<Profile>, StoreError> {
        let connection = self.db.lock()?;
        let mut statement = connection
            .prepare("SELECT json FROM profiles ORDER BY created_at")
            .map_err(db_error)?;
        let rows = statement
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(db_error)?;
        let mut profiles = Vec::new();
        for row in rows {
            let raw = row.map_err(db_error)?;
            profiles.push(deserialize::<Profile>(&raw)?);
        }
        Ok(profiles)
    }

    async fn get(&self, id: ProfileId) -> Result<Option<Profile>, StoreError> {
        let connection = self.db.lock()?;
        let raw: Option<String> = connection
            .query_row(
                "SELECT json FROM profiles WHERE id = ?1",
                params![id.to_string()],
                |row| row.get(0),
            )
            .optional()
            .map_err(db_error)?;
        match raw {
            Some(raw) => deserialize(&raw).map(Some),
            None => Ok(None),
        }
    }

    async fn upsert(&self, profile: &Profile) -> Result<(), StoreError> {
        let json = serialize(profile)?;
        let connection = self.db.lock()?;
        connection
            .execute(
                "INSERT INTO profiles (id, name, is_default, json, created_at) VALUES (?1,?2,?3,?4,?5) ON CONFLICT(id) DO UPDATE SET name = excluded.name, is_default = excluded.is_default, json = excluded.json",
                params![
                    profile.id.to_string(),
                    profile.name,
                    if profile.is_default { 1 } else { 0 },
                    json,
                    profile.created_at.to_rfc3339(),
                ],
            )
            .map_err(db_error)?;
        Ok(())
    }

    async fn delete(&self, id: ProfileId) -> Result<(), StoreError> {
        let connection = self.db.lock()?;
        connection
            .execute(
                "DELETE FROM profiles WHERE id = ?1",
                params![id.to_string()],
            )
            .map_err(db_error)?;
        Ok(())
    }
}

#[async_trait]
impl SettingsStore for SqliteStore {
    async fn load(&self) -> Result<AppSettings, StoreError> {
        let connection = self.db.lock()?;
        let raw: Option<String> = connection
            .query_row("SELECT json FROM settings WHERE id = 1", [], |row| {
                row.get(0)
            })
            .optional()
            .map_err(db_error)?;
        match raw {
            Some(raw) => deserialize(&raw),
            None => Ok(AppSettings::default()),
        }
    }

    async fn save(&self, settings: &AppSettings) -> Result<(), StoreError> {
        let json = serialize(settings)?;
        let connection = self.db.lock()?;
        connection
            .execute(
                "INSERT INTO settings (id, json) VALUES (1, ?1) ON CONFLICT(id) DO UPDATE SET json = excluded.json",
                params![json],
            )
            .map_err(db_error)?;
        Ok(())
    }
}

#[async_trait]
impl OutputRootStore for SqliteStore {
    async fn list(&self) -> Result<Vec<OutputRoot>, StoreError> {
        let connection = self.db.lock()?;
        let mut statement = connection
            .prepare("SELECT id, path, created_at FROM output_roots ORDER BY created_at")
            .map_err(db_error)?;
        let rows = statement
            .query_map([], |row| {
                Ok(OutputRoot {
                    id: parse_id(row.get(0)?)?,
                    path: PathBuf::from(row.get::<_, String>(1)?),
                    created_at: parse_time(&row.get::<_, String>(2)?),
                })
            })
            .map_err(db_error)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db_error)
    }

    async fn get(&self, id: OutputRootId) -> Result<Option<OutputRoot>, StoreError> {
        let connection = self.db.lock()?;
        connection
            .query_row(
                "SELECT id, path, created_at FROM output_roots WHERE id = ?1",
                params![id.to_string()],
                |row| {
                    Ok(OutputRoot {
                        id: parse_id(row.get(0)?)?,
                        path: PathBuf::from(row.get::<_, String>(1)?),
                        created_at: parse_time(&row.get::<_, String>(2)?),
                    })
                },
            )
            .optional()
            .map_err(db_error)
    }

    async fn upsert(&self, root: &OutputRoot) -> Result<(), StoreError> {
        let connection = self.db.lock()?;
        connection
            .execute(
                "INSERT INTO output_roots (id, path, created_at) VALUES (?1,?2,?3) ON CONFLICT(id) DO UPDATE SET path = excluded.path",
                params![
                    root.id.to_string(),
                    root.path.to_string_lossy().to_string(),
                    root.created_at.to_rfc3339(),
                ],
            )
            .map_err(db_error)?;
        Ok(())
    }
}

#[async_trait]
impl ToolchainStore for SqliteStore {
    async fn active(&self) -> Result<Option<ToolchainRecord>, StoreError> {
        let connection = self.db.lock()?;
        let row: Option<(String, i64, String)> = connection
            .query_row(
                "SELECT manifest_json, active, health FROM toolchain_sets WHERE active = 1 ORDER BY installed_at DESC LIMIT 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()
            .map_err(db_error)?;
        match row {
            Some((raw, active, health)) => {
                let mut record: ToolchainRecord = deserialize(&raw)?;
                // The columns are the authority for the mutable state. The JSON
                // document is a snapshot written at install time and would
                // otherwise report the health and the active flag from then.
                record.active = active != 0;
                record.health = health;
                Ok(Some(record))
            }
            None => Ok(None),
        }
    }

    async fn list(&self) -> Result<Vec<ToolchainRecord>, StoreError> {
        let connection = self.db.lock()?;
        let mut statement = connection
            .prepare(
                "SELECT manifest_json, active, health FROM toolchain_sets ORDER BY installed_at DESC",
            )
            .map_err(db_error)?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })
            .map_err(db_error)?;
        let mut records = Vec::new();
        for row in rows {
            let (raw, active, health) = row.map_err(db_error)?;
            // A record written by an older build may not match the current
            // shape. Skipping it keeps the remaining sets usable; the row can
            // still be removed by its set id.
            if let Ok(mut record) = deserialize::<ToolchainRecord>(&raw) {
                record.active = active != 0;
                record.health = health;
                records.push(record);
            }
        }
        Ok(records)
    }

    async fn insert(&self, record: &ToolchainRecord) -> Result<(), StoreError> {
        let json = serialize(record)?;
        let components = serialize(&record.components)?;
        let connection = self.db.lock()?;
        connection
            .execute(
                "INSERT INTO toolchain_sets (set_id, manifest_json, installed_at, active, health, components_json) VALUES (?1,?2,?3,?4,?5,?6) ON CONFLICT(set_id) DO UPDATE SET manifest_json = excluded.manifest_json, health = excluded.health, components_json = excluded.components_json",
                params![
                    record.set_id,
                    json,
                    record.installed_at.to_rfc3339(),
                    if record.active { 1 } else { 0 },
                    record.health,
                    components,
                ],
            )
            .map_err(db_error)?;
        Ok(())
    }

    async fn activate(&self, set_id: &str) -> Result<(), StoreError> {
        let mut connection = self.db.lock()?;
        let transaction = connection.transaction().map_err(db_error)?;
        transaction
            .execute("UPDATE toolchain_sets SET active = 0", [])
            .map_err(db_error)?;
        transaction
            .execute(
                "UPDATE toolchain_sets SET active = 1 WHERE set_id = ?1",
                params![set_id],
            )
            .map_err(db_error)?;
        transaction.commit().map_err(db_error)
    }

    async fn update_health(&self, set_id: &str, health: &str) -> Result<(), StoreError> {
        let connection = self.db.lock()?;
        connection
            .execute(
                "UPDATE toolchain_sets SET health = ?2 WHERE set_id = ?1",
                params![set_id, health],
            )
            .map_err(db_error)?;
        Ok(())
    }

    async fn referenced_set_ids(&self) -> Result<Vec<String>, StoreError> {
        let connection = self.db.lock()?;
        let mut statement = connection
            .prepare(
                "SELECT DISTINCT toolchain_set_id FROM jobs WHERE toolchain_set_id IS NOT NULL",
            )
            .map_err(db_error)?;
        let rows = statement
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(db_error)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db_error)
    }

    async fn remove(&self, set_id: &str) -> Result<(), StoreError> {
        let connection = self.db.lock()?;
        connection
            .execute(
                "DELETE FROM toolchain_sets WHERE set_id = ?1",
                params![set_id],
            )
            .map_err(db_error)?;
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct StoredMove {
    source: String,
    target: String,
    moved: bool,
}

fn encode_plan(plan: &FinalizePlan) -> Result<(String, String), StoreError> {
    let entry = serialize(&plan.entry)?;
    let moves: Vec<StoredMove> = plan
        .moves
        .iter()
        .map(|item| StoredMove {
            source: item.source.to_string_lossy().to_string(),
            target: item.target.to_string_lossy().to_string(),
            moved: item.moved,
        })
        .collect();
    let moves = serialize(&moves)?;
    Ok((entry, moves))
}

fn decode_plan(task_id: TaskId, entry: &str, moves: &str) -> Result<FinalizePlan, StoreError> {
    let entry: LibraryEntry = deserialize(entry)?;
    let moves: Vec<StoredMove> = deserialize(moves)?;
    Ok(FinalizePlan {
        task_id,
        entry,
        moves: moves
            .into_iter()
            .map(|item| FinalizeMove {
                source: PathBuf::from(item.source),
                target: PathBuf::from(item.target),
                moved: item.moved,
            })
            .collect(),
    })
}

#[async_trait]
impl FinalizeStore for SqliteStore {
    async fn save_plan(&self, plan: &FinalizePlan) -> Result<(), StoreError> {
        let (entry, moves) = encode_plan(plan)?;
        let connection = self.db.lock()?;
        connection
            .execute(
                "INSERT INTO finalize_plans (task_id, entry_json, moves_json) VALUES (?1,?2,?3) ON CONFLICT(task_id) DO UPDATE SET entry_json = excluded.entry_json, moves_json = excluded.moves_json",
                params![plan.task_id.to_string(), entry, moves],
            )
            .map_err(db_error)?;
        Ok(())
    }

    async fn load_plan(&self, task_id: TaskId) -> Result<Option<FinalizePlan>, StoreError> {
        let connection = self.db.lock()?;
        let row: Option<(String, String)> = connection
            .query_row(
                "SELECT entry_json, moves_json FROM finalize_plans WHERE task_id = ?1",
                params![task_id.to_string()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(db_error)?;
        match row {
            Some((entry, moves)) => decode_plan(task_id, &entry, &moves).map(Some),
            None => Ok(None),
        }
    }

    async fn mark_move_done(&self, task_id: TaskId, target: &str) -> Result<(), StoreError> {
        let connection = self.db.lock()?;
        let row: Option<(String, String)> = connection
            .query_row(
                "SELECT entry_json, moves_json FROM finalize_plans WHERE task_id = ?1",
                params![task_id.to_string()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(db_error)?;
        let Some((entry, moves)) = row else {
            return Ok(());
        };
        let mut plan = decode_plan(task_id, &entry, &moves)?;
        for item in &mut plan.moves {
            if item.target.to_string_lossy() == target {
                item.moved = true;
            }
        }
        let (entry, moves) = encode_plan(&plan)?;
        connection
            .execute(
                "UPDATE finalize_plans SET entry_json = ?2, moves_json = ?3 WHERE task_id = ?1",
                params![task_id.to_string(), entry, moves],
            )
            .map_err(db_error)?;
        Ok(())
    }

    async fn delete_plan(&self, task_id: TaskId) -> Result<(), StoreError> {
        let connection = self.db.lock()?;
        connection
            .execute(
                "DELETE FROM finalize_plans WHERE task_id = ?1",
                params![task_id.to_string()],
            )
            .map_err(db_error)?;
        Ok(())
    }
}

/// Exposes the connection for diagnostics that need direct counts.
pub fn database_of(store: &SqliteStore) -> &Arc<Database> {
    &store.db
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    use chrono::Utc;
    use watermelon_domain::{MediaItem, ThemeMode, ToolchainComponentRecord};
    use watermelon_ports::{
        FinalizeMove, FinalizePlan, FinalizeStore, JobStore, LibraryStore, OutputRootStore,
        SettingsStore, TaskStore, ToolchainStore,
    };

    fn temp_dir() -> PathBuf {
        let path = std::env::temp_dir().join(format!("watermelon-store-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&path).expect("temp dir");
        path
    }

    fn store() -> (PathBuf, Arc<Database>, SqliteStore) {
        let directory = temp_dir();
        let database = Arc::new(Database::open(&directory.join("test.db")).expect("database"));
        (directory, database.clone(), SqliteStore::new(database))
    }

    fn item(index: u32) -> MediaItem {
        MediaItem {
            index,
            source_id: format!("source-{index}"),
            url: format!("https://example.com/{index}"),
            playlist_url: None,
            playlist_index: None,
            title: format!("Item {index}"),
            uploader: Some("Uploader".to_string()),
            duration_seconds: Some(60),
            thumbnail_url: None,
            already_downloaded: false,
            video_heights: vec![1080],
        }
    }

    fn job() -> (Job, JobManifest) {
        let manifest = JobManifest {
            total: 1,
            items: vec![item(0)],
            truncated: false,
        };
        let job = Job::new(
            JobSource::Url {
                url: "https://example.com/v".to_string(),
            },
            EngineId::new("fake"),
            None,
            None,
            None,
            "Example".to_string(),
            DownloadOptions::default(),
            NamingTemplates::default(),
            manifest.total,
            Utc::now(),
        );
        (job, manifest)
    }

    fn task(job_id: JobId, index: u32) -> Task {
        Task {
            id: TaskId::new(),
            job_id,
            index,
            source_id: format!("source-{index}"),
            url: "https://example.com/video".to_string(),
            playlist_url: None,
            playlist_index: None,
            title: format!("Task {index}"),
            uploader: Some("Uploader".to_string()),
            host: "example.com".to_string(),
            state: TaskState::Pending,
            attempts: 0,
            error: None,
            created_at: Utc::now(),
            updated_at: Utc::now(),
            started_at: None,
            finished_at: None,
        }
    }

    #[tokio::test]
    async fn jobs_and_manifests_survive_a_roundtrip() {
        let (directory, database, store) = store();
        let (job, manifest) = job();
        store.insert_job(&job, &manifest).await.expect("insert");
        let loaded = store.get_job(job.id).await.expect("get").expect("job");
        assert_eq!(loaded.title, "Example");
        assert_eq!(loaded.source, job.source);
        let loaded_manifest = store
            .load_manifest(job.id)
            .await
            .expect("manifest")
            .expect("manifest row");
        assert_eq!(loaded_manifest.total, 1);
        assert_eq!(loaded_manifest.items[0].title, "Item 0");
        assert_eq!(store.list_jobs(10).await.expect("list").len(), 1);

        store.delete_job(job.id).await.expect("delete");
        assert!(store.get_job(job.id).await.expect("get").is_none());
        drop(store);
        drop(database);
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[tokio::test]
    async fn a_running_task_is_recovered_as_interrupted() {
        let (directory, database, store) = store();
        let (job, manifest) = job();
        store.insert_job(&job, &manifest).await.expect("job");
        let task = task(job.id, 0);
        store
            .insert_tasks(std::slice::from_ref(&task))
            .await
            .expect("task");
        assert_eq!(store.pending_tasks().await.expect("pending").len(), 1);

        let mut running = task.clone();
        running.state = TaskState::Running;
        store.update_task(&running).await.expect("update");
        assert_eq!(store.reset_interrupted().await.expect("reset"), 1);
        let loaded = store.get_task(task.id).await.expect("get").expect("task");
        assert_eq!(loaded.state, TaskState::Interrupted);
        assert_eq!(
            store
                .count_in_states(job.id, &[TaskState::Interrupted])
                .await
                .expect("count"),
            1
        );
        assert_eq!(
            store.list_tasks(job.id, 0, 10).await.expect("list").len(),
            1
        );

        store.delete_task(task.id).await.expect("delete");
        assert!(store.get_task(task.id).await.expect("get").is_none());
        drop(store);
        drop(database);
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[tokio::test]
    async fn materializing_a_batch_advances_the_cursor() {
        let (directory, database, store) = store();
        let (job, manifest) = job();
        store.insert_job(&job, &manifest).await.expect("job");
        let tasks = vec![task(job.id, 0), task(job.id, 1)];
        store
            .insert_tasks_with_progress(job.id, &tasks, 2)
            .await
            .expect("materialize");
        let stored = store.get_job(job.id).await.expect("get").expect("job");
        assert_eq!(stored.materialized_count, 2);
        assert_eq!(
            store.list_tasks(job.id, 0, 10).await.expect("tasks").len(),
            2
        );
        drop(store);
        drop(database);
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[tokio::test]
    async fn a_canceling_task_is_recovered_as_interrupted() {
        let (directory, database, store) = store();
        let (job, manifest) = job();
        store.insert_job(&job, &manifest).await.expect("job");
        let mut canceling = task(job.id, 0);
        canceling.state = TaskState::Canceling;
        store
            .insert_tasks(std::slice::from_ref(&canceling))
            .await
            .expect("task");
        assert_eq!(store.reset_interrupted().await.expect("reset"), 1);
        let loaded = store
            .get_task(canceling.id)
            .await
            .expect("get")
            .expect("task");
        assert_eq!(loaded.state, TaskState::Interrupted);
        drop(store);
        drop(database);
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[tokio::test]
    async fn settings_and_output_roots_roundtrip() {
        let (directory, database, store) = store();
        let settings = AppSettings {
            theme: ThemeMode::Dark,
            quick_download: watermelon_domain::QuickDownloadSettings {
                height: 720,
                ..Default::default()
            },
            ..AppSettings::default()
        };
        store.save(&settings).await.expect("save");
        let loaded = store.load().await.expect("load");
        assert_eq!(loaded.theme, ThemeMode::Dark);
        assert_eq!(loaded.quick_download.height, 720);

        let root = OutputRoot {
            id: OutputRootId::new(),
            path: PathBuf::from("C:\\out"),
            created_at: Utc::now(),
        };
        OutputRootStore::upsert(&store, &root)
            .await
            .expect("upsert");
        assert_eq!(
            OutputRootStore::get(&store, root.id)
                .await
                .expect("get")
                .expect("root")
                .path,
            root.path
        );
        assert_eq!(OutputRootStore::list(&store).await.expect("list").len(), 1);
        drop(store);
        drop(database);
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[tokio::test]
    async fn library_entries_are_searchable_and_removable() {
        let (directory, database, store) = store();
        let (job, manifest) = job();
        store.insert_job(&job, &manifest).await.expect("job");
        let task = task(job.id, 0);
        store
            .insert_tasks(std::slice::from_ref(&task))
            .await
            .expect("task");

        let entry_id = LibraryEntryId::new();
        let entry = LibraryEntry {
            id: entry_id,
            task_id: task.id,
            source_url: "https://example.com/v".to_string(),
            source_key: "fake:source-0".to_string(),
            engine_id: EngineId::new("fake"),
            title: "Hello world".to_string(),
            uploader: Some("Uploader".to_string()),
            duration_seconds: Some(60),
            thumbnail: None,
            created_at: Utc::now(),
            artifacts: vec![Artifact {
                id: watermelon_domain::ArtifactId::new(),
                library_entry_id: entry_id,
                task_id: task.id,
                root_id: OutputRootId::new(),
                kind: ArtifactKind::Video,
                relative_path: SafeRelativePath::new("video.mp4").expect("path"),
                size_bytes: 4,
                created_at: Utc::now(),
            }],
        };
        store.insert_entry(&entry).await.expect("entry");

        let found = store.search("hello", 0, 10).await.expect("search");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, entry_id);
        assert_eq!(
            store
                .sizes_for_tasks(&[task.id])
                .await
                .expect("sizes")
                .get(&task.id),
            Some(&4)
        );
        assert_eq!(
            store
                .entries_for_tasks(&[task.id])
                .await
                .expect("entries")
                .len(),
            1
        );

        LibraryStore::delete(&store, entry_id)
            .await
            .expect("delete");
        assert!(LibraryStore::get(&store, entry_id)
            .await
            .expect("get")
            .is_none());
        drop(store);
        drop(database);
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[tokio::test]
    async fn toolchains_and_finalize_plans_roundtrip() {
        let (directory, database, store) = store();
        let record = ToolchainRecord {
            set_id: "set-1".to_string(),
            manifest_json: "{}".to_string(),
            installed_at: Utc::now(),
            active: true,
            health: "healthy".to_string(),
            components: vec![ToolchainComponentRecord {
                component_id: "python".to_string(),
                version: "3.13".to_string(),
                path: "C:\\tool".to_string(),
                license: "PSF".to_string(),
                source_url: "https://python.org".to_string(),
            }],
        };
        ToolchainStore::insert(&store, &record)
            .await
            .expect("insert");
        store.activate("set-1").await.expect("activate");
        assert_eq!(
            store.active().await.expect("active").expect("set").set_id,
            "set-1"
        );
        store
            .update_health("set-1", "broken")
            .await
            .expect("health");
        assert_eq!(
            ToolchainStore::list(&store).await.expect("list")[0].health,
            "broken"
        );

        // A second set proves that activation moves the flag instead of leaving
        // both records marked active in their stored snapshots.
        let second = ToolchainRecord {
            set_id: "set-2".to_string(),
            manifest_json: "{}".to_string(),
            installed_at: Utc::now(),
            active: false,
            health: "healthy".to_string(),
            components: Vec::new(),
        };
        ToolchainStore::insert(&store, &second)
            .await
            .expect("second");
        store.activate("set-2").await.expect("activate second");
        let listed = ToolchainStore::list(&store).await.expect("list");
        assert_eq!(listed.len(), 2);
        assert!(
            listed
                .iter()
                .find(|record| record.set_id == "set-2")
                .unwrap()
                .active
        );
        assert!(
            !listed
                .iter()
                .find(|record| record.set_id == "set-1")
                .unwrap()
                .active
        );
        assert_eq!(
            store.active().await.expect("active").expect("set").set_id,
            "set-2"
        );

        assert!(store.referenced_set_ids().await.expect("refs").is_empty());
        store.remove("set-1").await.expect("remove");
        store.remove("set-2").await.expect("remove");
        assert!(store.active().await.expect("active").is_none());

        let task_id = TaskId::new();
        let entry = LibraryEntry {
            id: LibraryEntryId::new(),
            task_id,
            source_url: "https://example.com".to_string(),
            source_key: "fake:source".to_string(),
            engine_id: EngineId::new("fake"),
            title: "Plan".to_string(),
            uploader: None,
            duration_seconds: None,
            thumbnail: None,
            created_at: Utc::now(),
            artifacts: Vec::new(),
        };
        let plan = FinalizePlan {
            task_id,
            entry,
            moves: vec![FinalizeMove {
                source: PathBuf::from("a"),
                target: PathBuf::from("b"),
                moved: false,
            }],
        };
        store.save_plan(&plan).await.expect("plan");
        let loaded = store.load_plan(task_id).await.expect("load").expect("plan");
        assert_eq!(loaded.moves.len(), 1);
        store.mark_move_done(task_id, "b").await.expect("move");
        assert!(
            store
                .load_plan(task_id)
                .await
                .expect("load")
                .expect("plan")
                .moves[0]
                .moved
        );
        store.delete_plan(task_id).await.expect("delete plan");
        assert!(store.load_plan(task_id).await.expect("load").is_none());
        drop(store);
        drop(database);
        let _ = std::fs::remove_dir_all(&directory);
    }
}
