//! Integration tests for the finalizer.
//!
//! The finalizer lives in the application crate, but its contract is storage and
//! filesystem work. The tests therefore live here, where the real SQLite store
//! and the real filesystem implementation are allowed dependencies.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use chrono::Utc;
use watermelon_application::{FinalizeRequest, Finalizer};
use watermelon_domain::{
    EngineId, LibraryEntry, LibraryEntryId, NamingTemplates, OutputRootId, Task, TaskId, TaskState,
};
use watermelon_infrastructure::{Database, SqliteStore, StdFileSystem, SystemClock};
use watermelon_ports::{
    FinalizeMove, FinalizePlan, FinalizeStore, LibraryStore, LogEntry, LogError, Logger,
};

struct TestLogger;

#[async_trait]
impl Logger for TestLogger {
    fn log(&self, _entry: LogEntry) {}
    async fn tail(&self, _lines: usize) -> Result<Vec<String>, LogError> {
        Ok(Vec::new())
    }
}

struct TestDir {
    path: PathBuf,
}

impl TestDir {
    fn new() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "watermelon-finalizer-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&path).expect("temp dir");
        Self { path }
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn build(root: &Path) -> (Arc<Finalizer>, Arc<SqliteStore>) {
    let database = Arc::new(Database::open(&root.join("test.db")).expect("database"));
    let store = Arc::new(SqliteStore::new(database));
    let finalizer = Arc::new(Finalizer::new(
        Arc::new(StdFileSystem),
        store.clone(),
        store.clone(),
        Arc::new(TestLogger),
        Arc::new(SystemClock),
    ));
    (finalizer, store)
}

fn task(index: u32, title: &str) -> Task {
    Task {
        id: TaskId::new(),
        job_id: watermelon_domain::JobId::new(),
        index,
        source_id: format!("source-{index}"),
        url: "https://example.com/v".to_string(),
        playlist_url: None,
        playlist_index: None,
        title: title.to_string(),
        uploader: Some("Uploader".to_string()),
        host: "example.com".to_string(),
        state: TaskState::Finalizing,
        attempts: 0,
        error: None,
        created_at: Utc::now(),
        updated_at: Utc::now(),
        started_at: None,
        finished_at: None,
    }
}

fn request(task: Task, root: &Path, staging: PathBuf) -> FinalizeRequest {
    FinalizeRequest {
        task,
        engine_id: EngineId::new("fake"),
        source_url: "https://example.com/v".to_string(),
        output_root: root.to_path_buf(),
        root_id: OutputRootId::new(),
        staging,
        templates: NamingTemplates::default(),
    }
}

fn stage(root: &Path, task: &Task, name: &str) -> PathBuf {
    let staging = root.join("staging").join(task.id.to_string());
    std::fs::create_dir_all(&staging).expect("staging");
    std::fs::write(staging.join(name), b"data").expect("artifact");
    staging
}

#[tokio::test]
async fn finalizing_moves_the_primary_file_and_records_it() {
    let directory = TestDir::new();
    let root = directory.path.join("out");
    std::fs::create_dir_all(&root).expect("output");
    let (finalizer, store) = build(&directory.path);
    let task = task(0, "Example");
    let staging = stage(&root, &task, "video.mp4");

    let entry = finalizer
        .finalize(request(task.clone(), &root, staging.clone()))
        .await
        .expect("finalize");
    assert_eq!(entry.artifacts.len(), 1);
    let path = root.join(entry.artifacts[0].relative_path.to_path_buf());
    assert!(path.exists());
    assert!(!staging.exists());
    assert!(LibraryStore::get(&*store, entry.id)
        .await
        .expect("get")
        .is_some());
}

#[tokio::test]
async fn concurrent_finalizations_never_replace_each_other() {
    let directory = TestDir::new();
    let root = directory.path.join("out");
    std::fs::create_dir_all(&root).expect("output");
    let (finalizer, _store) = build(&directory.path);
    let first = task(0, "Same");
    let second = task(1, "Same");
    let first_staging = stage(&root, &first, "video.mp4");
    let second_staging = stage(&root, &second, "video.mp4");

    let (first_entry, second_entry) = tokio::join!(
        finalizer.finalize(request(first, &root, first_staging)),
        finalizer.finalize(request(second, &root, second_staging))
    );
    let first_entry = first_entry.expect("first");
    let second_entry = second_entry.expect("second");
    assert_ne!(
        first_entry.artifacts[0].relative_path,
        second_entry.artifacts[0].relative_path
    );
    assert!(root
        .join(first_entry.artifacts[0].relative_path.to_path_buf())
        .exists());
    assert!(root
        .join(second_entry.artifacts[0].relative_path.to_path_buf())
        .exists());
}

#[tokio::test]
async fn an_existing_target_is_never_overwritten() {
    let directory = TestDir::new();
    let root = directory.path.join("out");
    std::fs::create_dir_all(&root).expect("output");
    let (finalizer, store) = build(&directory.path);
    let task = task(0, "Existing");
    let staging = stage(&root, &task, "video.mp4");
    let target = root.join("taken.mp4");
    std::fs::write(&target, b"external").expect("external file");

    let entry = LibraryEntry {
        id: LibraryEntryId::new(),
        task_id: task.id,
        source_url: "https://example.com/v".to_string(),
        source_key: "fake:source-0".to_string(),
        engine_id: EngineId::new("fake"),
        title: "Existing".to_string(),
        uploader: None,
        duration_seconds: None,
        thumbnail: None,
        created_at: Utc::now(),
        artifacts: Vec::new(),
    };
    let plan = FinalizePlan {
        task_id: task.id,
        entry,
        moves: vec![FinalizeMove {
            source: staging.join("video.mp4"),
            target: target.clone(),
            moved: false,
        }],
    };
    FinalizeStore::save_plan(&*store, &plan)
        .await
        .expect("plan");

    let result = finalizer.finalize(request(task, &root, staging)).await;
    assert!(result.is_err());
    assert_eq!(std::fs::read(&target).expect("read"), b"external");
}

#[tokio::test]
async fn a_journal_with_missing_files_is_an_error() {
    let directory = TestDir::new();
    let root = directory.path.join("out");
    std::fs::create_dir_all(&root).expect("output");
    let (finalizer, store) = build(&directory.path);
    let task = task(0, "Missing");
    let entry = LibraryEntry {
        id: LibraryEntryId::new(),
        task_id: task.id,
        source_url: "https://example.com/v".to_string(),
        source_key: "fake:source-0".to_string(),
        engine_id: EngineId::new("fake"),
        title: "Missing".to_string(),
        uploader: None,
        duration_seconds: None,
        thumbnail: None,
        created_at: Utc::now(),
        artifacts: Vec::new(),
    };
    let plan = FinalizePlan {
        task_id: task.id,
        entry,
        moves: vec![FinalizeMove {
            source: root.join("gone"),
            target: root.join("gone-target"),
            moved: false,
        }],
    };
    FinalizeStore::save_plan(&*store, &plan)
        .await
        .expect("plan");

    let result = finalizer
        .finalize(request(task, &root, root.join("staging")))
        .await;
    assert!(result.is_err());
}
