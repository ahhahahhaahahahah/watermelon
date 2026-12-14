//! Core events published to every connected client.
//!
//! The bus assigns a monotonic sequence number. Clients that fall behind get a
//! fresh snapshot instead of an unbounded history.

use watermelon_domain::{
    AppSettings, Job, JobId, JobProgress, LibraryEntry, MediaItem, ProbeId, Task, TaskId,
    TaskProgress, ToolchainRecord, UpdateStatus,
};

#[derive(Debug, Clone)]
pub struct CoreWarning {
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone)]
pub enum ProbeEvent {
    Progress {
        probe_id: ProbeId,
        received: u64,
        total_hint: Option<u64>,
    },
    Item {
        probe_id: ProbeId,
        item: MediaItem,
        received: u64,
        total_hint: Option<u64>,
    },
    Finished {
        probe_id: ProbeId,
        title: String,
        total: u64,
        truncated: bool,
        error: Option<CoreWarning>,
    },
}

#[derive(Debug, Clone)]
pub enum CoreEvent {
    JobChanged(Job),
    TaskChanged(Task),
    TaskProgress(TaskProgress),
    JobProgress(JobProgress),
    Probe(ProbeEvent),
    ToolchainChanged(ToolchainRecord),
    ToolchainInstallProgress {
        stage: String,
        component: String,
        downloaded: u64,
        total: u64,
        has_total: bool,
        set_id: String,
        error: Option<String>,
    },
    LibraryChanged(LibraryEntry),
    SettingsChanged(AppSettings),
    UpdateChanged(UpdateStatus),
    /// A job was removed by the user. Clients drop the row instead of waiting
    /// for a snapshot.
    JobRemoved(JobId),
    /// One task was removed by the user.
    TaskRemoved(TaskId),
    Warning(CoreWarning),
    /// The core is stopping. `for_update` tells a client that an installer is
    /// about to replace application files, so the client must exit instead of
    /// reconnecting to the old process.
    ShuttingDown {
        for_update: bool,
    },
}

impl CoreEvent {
    /// Progress events are dropped first when a client cannot keep up.
    pub fn is_progress(&self) -> bool {
        matches!(
            self,
            CoreEvent::TaskProgress(_)
                | CoreEvent::JobProgress(_)
                | CoreEvent::Probe(ProbeEvent::Progress { .. })
                | CoreEvent::Probe(ProbeEvent::Item { .. })
        )
    }

    pub fn job_id(&self) -> Option<JobId> {
        match self {
            CoreEvent::JobChanged(job) => Some(job.id),
            CoreEvent::TaskChanged(task) => Some(task.job_id),
            CoreEvent::TaskProgress(progress) => Some(progress.job_id),
            CoreEvent::JobProgress(progress) => Some(progress.job_id),
            CoreEvent::JobRemoved(job_id) => Some(*job_id),
            _ => None,
        }
    }
}

pub trait EventBus: Send + Sync {
    fn publish(&self, event: CoreEvent);
}
