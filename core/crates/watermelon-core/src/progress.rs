//! Progress cache.
//!
//! Task progress is high frequency and never written to the database on every
//! tick. The cache keeps the latest observation per task and aggregates it per
//! job, so a snapshot and a progress tick are both cheap to build.

use std::collections::HashMap;
use std::sync::Mutex;

use chrono::Utc;
use watermelon_domain::{JobId, JobProgress, TaskId, TaskProgress};

/// One finished task contribution.
///
/// Results are keyed by task id instead of being accumulated into counters:
/// retrying a failed task, removing a card or cancelling an item must remove
/// exactly that task's contribution and never leave a stale count behind.
#[derive(Clone, Copy)]
struct FinishedTask {
    failed: bool,
    downloaded: u64,
    total: u64,
}

#[derive(Default)]
struct JobCounters {
    total: u64,
    finished: HashMap<TaskId, FinishedTask>,
}

pub struct ProgressCache {
    tasks: Mutex<HashMap<TaskId, TaskProgress>>,
    jobs: Mutex<HashMap<JobId, JobCounters>>,
}

impl ProgressCache {
    pub fn new() -> Self {
        Self {
            tasks: Mutex::new(HashMap::new()),
            jobs: Mutex::new(HashMap::new()),
        }
    }

    /// Stores the newest observation of a running task.
    pub fn update_task(&self, progress: TaskProgress) {
        if let Ok(mut tasks) = self.tasks.lock() {
            tasks.insert(progress.task_id, progress);
        }
    }

    pub fn task(&self, id: TaskId) -> Option<TaskProgress> {
        self.tasks
            .lock()
            .ok()
            .and_then(|tasks| tasks.get(&id).cloned())
    }

    /// Drops a task observation without touching the job counters.
    ///
    /// A paused, cancelled or retried task is not a result: only its live
    /// contribution disappears from the aggregate.
    pub fn task_stopped(&self, task_id: TaskId) {
        if let Ok(mut tasks) = self.tasks.lock() {
            tasks.remove(&task_id);
        }
    }

    pub fn set_job_total(&self, job: JobId, total: u64) {
        if let Ok(mut jobs) = self.jobs.lock() {
            jobs.entry(job).or_default().total = total;
        }
    }

    /// Records a finished task and removes its live observation.
    pub fn task_finished(
        &self,
        task_id: TaskId,
        job: JobId,
        failed: bool,
        downloaded: u64,
        total: u64,
    ) {
        if let Ok(mut tasks) = self.tasks.lock() {
            tasks.remove(&task_id);
        }
        if let Ok(mut jobs) = self.jobs.lock() {
            jobs.entry(job).or_default().finished.insert(
                task_id,
                FinishedTask {
                    failed,
                    downloaded,
                    total,
                },
            );
        }
    }

    /// Stores a finished task contribution restored from the database.
    ///
    /// A restart loses live observations and the in-memory finished map. The
    /// caller seeds every completed or failed task so job counters remain true
    /// without touching the database on each progress tick.
    pub fn seed_finished(&self, task_id: TaskId, job: JobId, failed: bool) {
        if let Ok(mut jobs) = self.jobs.lock() {
            jobs.entry(job).or_default().finished.insert(
                task_id,
                FinishedTask {
                    failed,
                    downloaded: 0,
                    total: 0,
                },
            );
        }
    }

    /// Removes every trace of one task from a job.
    ///
    /// Used when a task is retried, removed or cancelled: the task is no longer
    /// a result of the job, so its old completed/failed contribution must go.
    pub fn task_cleared(&self, task_id: TaskId, job: JobId) {
        if let Ok(mut tasks) = self.tasks.lock() {
            tasks.remove(&task_id);
        }
        if let Ok(mut jobs) = self.jobs.lock() {
            if let Some(counters) = jobs.get_mut(&job) {
                counters.finished.remove(&task_id);
            }
        }
    }

    /// Aggregates one job.
    ///
    /// Speed is the sum of every live task, and remaining time is derived from
    /// the bytes the job still has to move. A job with no live task and no
    /// counters is unknown and returns `None`.
    pub fn get(&self, job: JobId) -> Option<JobProgress> {
        let tasks = self.tasks.lock().ok()?;
        let jobs = self.jobs.lock().ok()?;
        let counters = jobs.get(&job);
        let mut completed = 0u64;
        let mut failed = 0u64;
        let mut downloaded = 0u64;
        let mut total = 0u64;
        if let Some(counters) = counters {
            for finished in counters.finished.values() {
                if finished.failed {
                    failed += 1;
                } else {
                    completed += 1;
                }
                downloaded = downloaded.saturating_add(finished.downloaded);
                total = total.saturating_add(finished.total);
            }
        }
        let mut total_tasks = counters.map(|value| value.total).unwrap_or(0);
        let mut speed = 0u64;
        let mut live = false;
        for progress in tasks.values().filter(|value| value.job_id == job) {
            live = true;
            speed = speed.saturating_add(progress.speed_bytes_per_second.unwrap_or(0));
            downloaded = downloaded.saturating_add(progress.downloaded_bytes.unwrap_or(0));
            if let Some(value) = progress.total_bytes {
                total = total.saturating_add(value);
            }
            total_tasks = total_tasks.max(u64::from(progress.item_count));
        }
        if counters.is_none() && !live {
            return None;
        }
        let remaining = total_tasks.saturating_sub(completed + failed);
        let eta = if total_tasks > 0 && remaining == 0 {
            Some(0)
        } else if speed > 0 && total > downloaded {
            Some((total - downloaded) / speed)
        } else {
            None
        };
        Some(JobProgress {
            job_id: job,
            completed_tasks: completed,
            failed_tasks: failed,
            total_tasks,
            downloaded_bytes: downloaded,
            total_bytes: total,
            speed_bytes_per_second: speed,
            eta_seconds: eta,
        })
    }

    pub fn snapshot_tasks(&self) -> Vec<TaskProgress> {
        self.tasks
            .lock()
            .map(|tasks| tasks.values().cloned().collect())
            .unwrap_or_default()
    }

    /// Removes every observation and counter of a job.
    pub fn clear_job(&self, job: JobId) {
        if let Ok(mut tasks) = self.tasks.lock() {
            tasks.retain(|_, progress| progress.job_id != job);
        }
        if let Ok(mut jobs) = self.jobs.lock() {
            jobs.remove(&job);
        }
    }

    /// Convenience constructor for an initial observation.
    pub fn initial(task_id: TaskId, job: JobId, item_index: u32, item_count: u32) -> TaskProgress {
        TaskProgress {
            task_id,
            job_id: job,
            phase: watermelon_domain::TransferPhase::Preparing,
            item_index,
            item_count,
            downloaded_bytes: None,
            total_bytes: None,
            total_is_estimate: false,
            speed_bytes_per_second: None,
            eta_seconds: None,
            message: None,
            updated_at: Utc::now(),
        }
    }
}

impl Default for ProgressCache {
    fn default() -> Self {
        Self::new()
    }
}
