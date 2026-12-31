//! Task previews.
//!
//! A preview is the thumbnail the engine reported for one item. The core fetches
//! it as soon as the task exists, independently of the media transfer, so the
//! downloads section can show a card before the file is ready.
//!
//! The image is interface state, not a download result: it lives next to the
//! database and never enters the output folder. A failed or absent thumbnail
//! leaves a marker, because a task without a preview must still produce a card.
//! Without the marker the row would wait for an attempt that can never succeed.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use tokio::sync::Semaphore;
use watermelon_domain::{JobManifest, Task, TaskId};
use watermelon_ports::{CoreEvent, EventBus, HttpClient, LogEntry, LogLevel, Logger, TaskStore};

/// Upper bound for one preview image. Thumbnails are small; the limit exists so
/// a misreported source cannot fill the data directory.
const MAX_PREVIEW_BYTES: u64 = 16 * 1024 * 1024;

/// Number of preview downloads that may run at the same time. A playlist of a
/// hundred items must not open a hundred connections.
const PARALLEL_DOWNLOADS: usize = 4;

const PREVIEW_FILE: &str = "preview.img";
const TEMPORARY_FILE: &str = "preview.tmp";
const MISSING_FILE: &str = "missing";

/// What the cache knows about one task preview.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreviewState {
    /// No attempt has finished yet.
    Pending,
    /// The image exists at this path.
    Ready(PathBuf),
    /// The source has no usable thumbnail; the card shows a placeholder.
    Missing,
}

/// File layout of the preview directory.
///
/// The cache is a plain file reader: the downloader writes the files and the
/// event bus reads the state while it serializes a task, so no lock is shared
/// between them.
pub struct PreviewCache {
    root: PathBuf,
}

impl PreviewCache {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    fn directory(&self, task: TaskId) -> PathBuf {
        self.root.join(task.to_string())
    }

    pub fn state(&self, task: TaskId) -> PreviewState {
        let directory = self.directory(task);
        let image = directory.join(PREVIEW_FILE);
        if image.is_file() {
            return PreviewState::Ready(image);
        }
        if directory.join(MISSING_FILE).is_file() {
            return PreviewState::Missing;
        }
        PreviewState::Pending
    }

    /// Removes every file of one task.
    pub fn remove(&self, task: TaskId) {
        let _ = std::fs::remove_dir_all(self.directory(task));
    }

    /// Removes directories that belong to tasks the core no longer knows.
    pub fn retain(&self, tasks: &HashSet<TaskId>) {
        let Ok(entries) = std::fs::read_dir(&self.root) else {
            return;
        };
        for entry in entries.flatten() {
            let Some(name) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            let Ok(id) = name.parse::<TaskId>() else {
                continue;
            };
            if !tasks.contains(&id) {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
    }
}

#[derive(Default)]
struct PreviewWork {
    inflight: HashSet<TaskId>,
    canceled: HashSet<TaskId>,
}

/// Downloads previews and reports when a task has one.
pub struct PreviewService {
    cache: Arc<PreviewCache>,
    http: Arc<dyn HttpClient>,
    tasks: Arc<dyn TaskStore>,
    events: Arc<dyn EventBus>,
    logger: Arc<dyn Logger>,
    /// Serializes the final directory write against task removal. It is never
    /// held across an await, so a short critical section is enough.
    work: Mutex<PreviewWork>,
    permits: Semaphore,
}

impl PreviewService {
    pub fn new(
        cache: Arc<PreviewCache>,
        http: Arc<dyn HttpClient>,
        tasks: Arc<dyn TaskStore>,
        events: Arc<dyn EventBus>,
        logger: Arc<dyn Logger>,
    ) -> Self {
        Self {
            cache,
            http,
            tasks,
            events,
            logger,
            work: Mutex::new(PreviewWork::default()),
            permits: Semaphore::new(PARALLEL_DOWNLOADS),
        }
    }

    pub fn cache(&self) -> &Arc<PreviewCache> {
        &self.cache
    }

    /// Removes a task preview and cancels an attempt that is still running.
    ///
    /// The cancel flag is checked under the same lock that performs the final
    /// directory write. A late download therefore cannot recreate a directory
    /// for a task that has already been removed.
    pub fn remove(&self, task_id: TaskId) {
        if let Ok(mut work) = self.work.lock() {
            if work.inflight.contains(&task_id) {
                work.canceled.insert(task_id);
            }
        }
        self.cache.remove(task_id);
    }

    /// Starts the preview attempt for one task.
    ///
    /// A finished attempt, a task that is already downloading and a task with no
    /// thumbnail all return immediately. The last case still writes the marker,
    /// so the task becomes visible with a placeholder.
    pub fn ensure(self: &Arc<Self>, task: Task, thumbnail_url: Option<String>) {
        let task_id = task.id;
        if self.cache.state(task_id) != PreviewState::Pending {
            return;
        }
        {
            let Ok(mut work) = self.work.lock() else {
                return;
            };
            if work.canceled.remove(&task_id) {
                return;
            }
            if !work.inflight.insert(task_id) {
                return;
            }
        }
        let service = Arc::clone(self);
        tokio::spawn(async move {
            let _permit = service.permits.acquire().await.ok();
            let directory = service.cache.directory(task_id);
            if let Err(error) = tokio::fs::create_dir_all(&directory).await {
                service.log_failure(task_id, error.to_string());
            }
            let mut downloaded = false;
            if let Some(url) = thumbnail_url.filter(|value| value.starts_with("http")) {
                let temporary = directory.join(TEMPORARY_FILE);
                match service
                    .http
                    .download_to_file(&url, &temporary, MAX_PREVIEW_BYTES, None)
                    .await
                {
                    Ok(size) if size > 0 => downloaded = true,
                    Ok(_) => {
                        let _ = tokio::fs::remove_file(&temporary).await;
                    }
                    Err(error) => {
                        service.log_failure(task_id, error.to_string());
                        let _ = tokio::fs::remove_file(&temporary).await;
                    }
                }
            }

            let canceled = {
                let Ok(mut work) = service.work.lock() else {
                    return;
                };
                let canceled = work.canceled.remove(&task_id);
                if !canceled {
                    let image = directory.join(PREVIEW_FILE);
                    let temporary = directory.join(TEMPORARY_FILE);
                    let mut ready = false;
                    if downloaded && std::fs::rename(&temporary, &image).is_ok() {
                        ready = true;
                    } else if downloaded {
                        let _ = std::fs::remove_file(&temporary);
                    }
                    if !ready {
                        let _ = std::fs::write(directory.join(MISSING_FILE), b"");
                    }
                }
                work.inflight.remove(&task_id);
                canceled
            };
            if canceled {
                let _ = tokio::fs::remove_dir_all(&directory).await;
                return;
            }
            // The task may have moved to another state while the image was
            // downloading, so the event carries the stored task, not the copy
            // that started the attempt.
            if let Ok(Some(current)) = service.tasks.get_task(task_id).await {
                service.events.publish(CoreEvent::TaskChanged(current));
            }
        });
    }

    /// Starts preview attempts for a freshly materialized task batch.
    pub async fn ensure_all(self: &Arc<Self>, tasks: &[Task], manifest: &JobManifest) {
        let mut thumbnails = HashMap::new();
        for item in &manifest.items {
            if let Some(url) = &item.thumbnail_url {
                thumbnails.insert(item.index, url.clone());
            }
        }
        for task in tasks {
            self.ensure(task.clone(), thumbnails.get(&task.index).cloned());
        }
    }

    fn log_failure(&self, task: TaskId, error: String) {
        self.logger.log(
            LogEntry::new(LogLevel::Debug, "preview", "preview is unavailable")
                .field("task_id", task.to_string())
                .field("error", error),
        );
    }
}
