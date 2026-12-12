//! Library entries.
//!
//! A library entry is the durable result of a task. Jobs can be removed from
//! the queue without touching the library, and library removal does not delete
//! files unless the user explicitly asks for it.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::artifact::Artifact;
use crate::ids::{LibraryEntryId, TaskId};
use crate::job::EngineId;
use crate::naming::SafeRelativePath;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LibraryEntry {
    pub id: LibraryEntryId,
    pub task_id: TaskId,
    pub source_url: String,
    pub source_key: String,
    pub engine_id: EngineId,
    pub title: String,
    pub uploader: Option<String>,
    pub duration_seconds: Option<u64>,
    pub thumbnail: Option<SafeRelativePath>,
    pub created_at: DateTime<Utc>,
    pub artifacts: Vec<Artifact>,
}

impl LibraryEntry {
    /// Primary artifact used by the UI for open and reveal actions.
    pub fn primary_artifact(&self) -> Option<&Artifact> {
        self.artifacts
            .iter()
            .find(|artifact| {
                matches!(
                    artifact.kind,
                    crate::artifact::ArtifactKind::Video | crate::artifact::ArtifactKind::Audio
                )
            })
            .or_else(|| self.artifacts.first())
    }
}
