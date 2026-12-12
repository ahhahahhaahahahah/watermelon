//! Progress cache.
//!
//! Task progress is high frequency and never written to the database on every
//! tick. The cache keeps the latest observation per task and aggregated counts
//! per job so snapshots are cheap.

use std::collections::HashMap;
use std::sync::Mutex;

use chrono::Utc;
use watermelon_domain::{JobId, JobProgress, TaskId, TaskProgress};

#[derive(Default)]
struct JobCounters {
    completed: u64,
    failed: u64,
    total: u64,
    downloaded: u64,
    total_bytes: u64,
    speed: u64,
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

    pub fn remove_task(&self, id: TaskId) {
        if let Ok(mut tasks) = self.tasks.lock() {
            tasks.remove(&id);
        }
    }

    pub fn set_job_total(&self, job: JobId, total: u64) {
        if let Ok(mut jobs) = self.jobs.lock() {
            jobs.entry(job).or_default().total = total;
        }
    }

    pub fn task_finished(&self, job: JobId, failed: bool, downloaded: u64, total: u64) {
        if let Ok(mut jobs) = self.jobs.lock() {
            let counters = jobs.entry(job).or_default();
            if failed {
                counters.failed += 1;
            } else {
                counters.completed += 1;
            }
            counters.downloaded = counters.downloaded.saturating_add(downloaded);
            counters.total_bytes = counters.total_bytes.saturating_add(total);
        }
    }

    pub fn set_speed(&self, job: JobId, speed: u64) {
        if let Ok(mut jobs) = self.jobs.lock() {
            jobs.entry(job).or_default().speed = speed;
        }
    }

    pub fn get(&self, job: JobId) -> Option<JobProgress> {
        let jobs = self.jobs.lock().ok()?;
        let counters = jobs.get(&job)?;
        let remaining = counters
            .total
            .saturating_sub(counters.completed + counters.failed);
        let eta = if counters.speed > 0 && counters.total_bytes > counters.downloaded {
            Some((counters.total_bytes - counters.downloaded) / counters.speed)
        } else if remaining == 0 {
            Some(0)
        } else {
            None
        };
        Some(JobProgress {
            job_id: job,
            completed_tasks: counters.completed,
            failed_tasks: counters.failed,
            total_tasks: counters.total,
            downloaded_bytes: counters.downloaded,
            total_bytes: counters.total_bytes,
            speed_bytes_per_second: counters.speed,
            eta_seconds: eta,
        })
    }

    pub fn all(&self) -> Vec<JobProgress> {
        let Ok(jobs) = self.jobs.lock() else {
            return Vec::new();
        };
        jobs.keys().filter_map(|job| self.get(*job)).collect()
    }

    pub fn snapshot_tasks(&self) -> Vec<TaskProgress> {
        self.tasks
            .lock()
            .map(|tasks| tasks.values().cloned().collect())
            .unwrap_or_default()
    }

    pub fn clear_job(&self, job: JobId) {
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
