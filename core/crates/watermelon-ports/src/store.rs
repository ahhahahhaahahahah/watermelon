//! Persistence ports.
//!
//! One trait per aggregate keeps the SQLite implementation honest and makes it
//! impossible for the scheduler to reach into unrelated tables.

use std::path::PathBuf;

use async_trait::async_trait;
use thiserror::Error;
use watermelon_domain::{
    AppSettings, CookieJar, CookieJarId, Job, JobId, JobManifest, LibraryEntry, LibraryEntryId,
    OutputRoot, OutputRootId, Profile, ProfileId, Task, TaskId, TaskState, ToolchainRecord,
};

#[derive(Debug, Clone, Error)]
pub enum StoreError {
    #[error("database error: {0}")]
    Database(String),
    #[error("serialization error: {0}")]
    Serialization(String),
    #[error("entity not found")]
    NotFound,
}

#[derive(Debug, Clone)]
pub struct MaterializationCursor {
    pub job_id: JobId,
    pub materialized: u32,
    pub total: u64,
}

#[derive(Debug, Clone)]
pub struct FinalizeMove {
    pub source: PathBuf,
    pub target: PathBuf,
    pub moved: bool,
}

#[derive(Debug, Clone)]
pub struct FinalizePlan {
    pub task_id: TaskId,
    pub entry: LibraryEntry,
    pub moves: Vec<FinalizeMove>,
}

#[async_trait]
pub trait JobStore: Send + Sync {
    async fn insert_job(&self, job: &Job, manifest: &JobManifest) -> Result<(), StoreError>;
    /// Inserts a job and binds a client request key in the same transaction.
    async fn insert_job_with_request(
        &self,
        job: &Job,
        manifest: &JobManifest,
        request_id: Option<&str>,
    ) -> Result<(), StoreError>;
    async fn find_job_by_request(&self, request_id: &str) -> Result<Option<Job>, StoreError>;
    async fn update_job(&self, job: &Job) -> Result<(), StoreError>;
    async fn get_job(&self, id: JobId) -> Result<Option<Job>, StoreError>;
    async fn list_jobs(&self, limit: u32) -> Result<Vec<Job>, StoreError>;
    async fn load_manifest(&self, id: JobId) -> Result<Option<JobManifest>, StoreError>;
    async fn jobs_for_materialization(&self) -> Result<Vec<MaterializationCursor>, StoreError>;
    async fn delete_job(&self, id: JobId) -> Result<(), StoreError>;
    async fn count_tasks(&self, job: JobId, states: &[TaskState]) -> Result<u64, StoreError>;
    /// Moves a probing job to queued and installs the resolved manifest.
    ///
    /// The state guard makes completion idempotent and prevents a late probe
    /// from resurrecting a job removed by the user.
    async fn complete_probe(
        &self,
        job: &Job,
        manifest: &JobManifest,
    ) -> Result<bool, StoreError>;
    /// Marks a probing job failed. Returns false when the job is gone or no
    /// longer probing.
    async fn fail_probe(&self, job: &Job) -> Result<bool, StoreError>;
    /// Jobs that were admitted and still need source resolution.
    async fn probing_jobs(&self) -> Result<Vec<Job>, StoreError>;
}

#[async_trait]
pub trait TaskStore: Send + Sync {
    async fn insert_tasks(&self, tasks: &[Task]) -> Result<(), StoreError>;
    /// Inserts a materialized batch and advances the job cursor in one
    /// transaction. A crash can never leave the cursor behind the tasks.
    async fn insert_tasks_with_progress(
        &self,
        job: JobId,
        tasks: &[Task],
        materialized: u32,
    ) -> Result<(), StoreError>;
    async fn update_task(&self, task: &Task) -> Result<(), StoreError>;
    async fn get_task(&self, id: TaskId) -> Result<Option<Task>, StoreError>;
    async fn list_tasks(
        &self,
        job: JobId,
        offset: u32,
        limit: u32,
    ) -> Result<Vec<Task>, StoreError>;
    async fn recent_tasks(&self, limit: u32) -> Result<Vec<Task>, StoreError>;
    async fn delete_task(&self, id: TaskId) -> Result<(), StoreError>;
    /// Returns every pending task in creation order. The scheduler starts all
    /// of them; the number of concurrent downloads is not capped by a setting.
    async fn pending_tasks(&self) -> Result<Vec<Task>, StoreError>;
    async fn tasks_in_states(
        &self,
        job: JobId,
        states: &[TaskState],
    ) -> Result<Vec<Task>, StoreError>;
    async fn reset_interrupted(&self) -> Result<u64, StoreError>;
    async fn count_in_states(&self, job: JobId, states: &[TaskState]) -> Result<u64, StoreError>;
    /// Finished tasks used to rebuild the job progress cache after a restart.
    async fn finished_task_states(&self) -> Result<Vec<(TaskId, JobId, bool)>, StoreError>;
}

#[async_trait]
pub trait LibraryStore: Send + Sync {
    async fn insert_entry(&self, entry: &LibraryEntry) -> Result<(), StoreError>;
    async fn search(
        &self,
        query: &str,
        offset: u32,
        limit: u32,
    ) -> Result<Vec<LibraryEntry>, StoreError>;
    async fn recent(&self, limit: u32) -> Result<Vec<LibraryEntry>, StoreError>;
    async fn entries_for_tasks(&self, tasks: &[TaskId]) -> Result<Vec<LibraryEntry>, StoreError>;
    async fn get(&self, id: LibraryEntryId) -> Result<Option<LibraryEntry>, StoreError>;
    async fn delete(&self, id: LibraryEntryId) -> Result<(), StoreError>;
    async fn history(&self, source_key: &str) -> Result<Option<LibraryEntryId>, StoreError>;
    async fn record_history(&self, source_key: &str, id: LibraryEntryId) -> Result<(), StoreError>;
    async fn sizes_for_tasks(
        &self,
        tasks: &[TaskId],
    ) -> Result<std::collections::HashMap<TaskId, u64>, StoreError>;
}

/// Cookie jar metadata. The encrypted contents live in the vault.
#[async_trait]
pub trait CookieStore: Send + Sync {
    async fn upsert(&self, jar: &CookieJar) -> Result<(), StoreError>;
    async fn get(&self, id: CookieJarId) -> Result<Option<CookieJar>, StoreError>;
    async fn list(&self) -> Result<Vec<CookieJar>, StoreError>;
    async fn delete(&self, id: CookieJarId) -> Result<(), StoreError>;
}

#[async_trait]
pub trait ProfileStore: Send + Sync {
    async fn list(&self) -> Result<Vec<Profile>, StoreError>;
    async fn get(&self, id: ProfileId) -> Result<Option<Profile>, StoreError>;
    async fn upsert(&self, profile: &Profile) -> Result<(), StoreError>;
    async fn delete(&self, id: ProfileId) -> Result<(), StoreError>;
}

#[async_trait]
pub trait SettingsStore: Send + Sync {
    async fn load(&self) -> Result<AppSettings, StoreError>;
    async fn save(&self, settings: &AppSettings) -> Result<(), StoreError>;
}

#[async_trait]
pub trait OutputRootStore: Send + Sync {
    async fn list(&self) -> Result<Vec<OutputRoot>, StoreError>;
    async fn get(&self, id: OutputRootId) -> Result<Option<OutputRoot>, StoreError>;
    async fn upsert(&self, root: &OutputRoot) -> Result<(), StoreError>;
}

#[async_trait]
pub trait ToolchainStore: Send + Sync {
    async fn active(&self) -> Result<Option<ToolchainRecord>, StoreError>;
    async fn list(&self) -> Result<Vec<ToolchainRecord>, StoreError>;
    async fn insert(&self, record: &ToolchainRecord) -> Result<(), StoreError>;
    async fn activate(&self, set_id: &str) -> Result<(), StoreError>;
    async fn update_health(&self, set_id: &str, health: &str) -> Result<(), StoreError>;
    async fn referenced_set_ids(&self) -> Result<Vec<String>, StoreError>;
    async fn remove(&self, set_id: &str) -> Result<(), StoreError>;
}

#[async_trait]
pub trait FinalizeStore: Send + Sync {
    async fn save_plan(&self, plan: &FinalizePlan) -> Result<(), StoreError>;
    async fn load_plan(&self, task_id: TaskId) -> Result<Option<FinalizePlan>, StoreError>;
    async fn mark_move_done(&self, task_id: TaskId, target: &str) -> Result<(), StoreError>;
    async fn delete_plan(&self, task_id: TaskId) -> Result<(), StoreError>;
}
