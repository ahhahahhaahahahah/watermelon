//! Progress models.
//!
//! Progress is an observation, not durable state. The scheduler coalesces it
//! and clients render it without writing every tick to the database.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::ids::{JobId, TaskId};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferPhase {
    Preparing,
    Downloading,
    Postprocessing,
    Finalizing,
}

impl TransferPhase {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Preparing => "preparing",
            Self::Downloading => "downloading",
            Self::Postprocessing => "postprocessing",
            Self::Finalizing => "finalizing",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskProgress {
    pub task_id: TaskId,
    pub job_id: JobId,
    pub phase: TransferPhase,
    pub item_index: u32,
    pub item_count: u32,
    pub downloaded_bytes: Option<u64>,
    pub total_bytes: Option<u64>,
    pub total_is_estimate: bool,
    pub speed_bytes_per_second: Option<u64>,
    pub eta_seconds: Option<u64>,
    pub message: Option<String>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobProgress {
    pub job_id: JobId,
    pub completed_tasks: u64,
    pub failed_tasks: u64,
    pub total_tasks: u64,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub speed_bytes_per_second: u64,
    pub eta_seconds: Option<u64>,
}
