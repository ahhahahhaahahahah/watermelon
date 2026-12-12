//! Task entity.
//!
//! A task is a single media item being downloaded. Every task owns exactly one
//! engine process while running, which keeps progress, retries and cancellation
//! honest.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::ids::{JobId, TaskId};
use crate::job::ErrorInfo;
use crate::state::TaskState;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Task {
    pub id: TaskId,
    pub job_id: JobId,
    pub index: u32,
    pub source_id: String,
    pub url: String,
    pub playlist_url: Option<String>,
    pub playlist_index: Option<u32>,
    pub title: String,
    pub uploader: Option<String>,
    pub host: String,
    pub state: TaskState,
    pub attempts: u32,
    pub error: Option<ErrorInfo>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
}
