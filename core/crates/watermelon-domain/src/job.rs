//! Job entity.
//!
//! A job is a user operation: one source, one option and naming snapshot, one
//! manifest. It is not a library record and it does not own downloaded files.

use std::fmt;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::ids::{JobId, OutputRootId, ProfileId, ToolchainSetId};
use crate::naming::NamingTemplates;
use crate::options::DownloadOptions;
use crate::state::JobState;

/// Stable engine identifier, for example `yt-dlp`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct EngineId(String);

impl EngineId {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for EngineId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorInfo {
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Job {
    pub id: JobId,
    pub source_url: String,
    pub engine_id: EngineId,
    pub toolchain_set_id: Option<ToolchainSetId>,
    pub profile_id: Option<ProfileId>,
    pub output_root_id: Option<OutputRootId>,
    pub title: String,
    pub state: JobState,
    pub options: DownloadOptions,
    /// Naming templates frozen when the job was created.
    pub naming: NamingTemplates,
    pub manifest_total: u64,
    pub materialized_count: u32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub error: Option<ErrorInfo>,
}

impl Job {
    /// Builds a ready job. Probing happens before this point.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        source_url: String,
        engine_id: EngineId,
        toolchain_set_id: Option<ToolchainSetId>,
        profile_id: Option<ProfileId>,
        output_root_id: Option<OutputRootId>,
        title: String,
        options: DownloadOptions,
        naming: NamingTemplates,
        manifest_total: u64,
        now: DateTime<Utc>,
    ) -> Self {
        Self {
            id: JobId::new(),
            source_url,
            engine_id,
            toolchain_set_id,
            profile_id,
            output_root_id,
            title,
            state: JobState::Ready,
            options,
            naming,
            manifest_total,
            materialized_count: 0,
            created_at: now,
            updated_at: now,
            error: None,
        }
    }
}
