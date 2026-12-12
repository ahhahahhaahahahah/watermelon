//! Engine trait and request types.

use std::path::PathBuf;

use async_trait::async_trait;
use watermelon_domain::{DownloadOptions, EngineHealth, JobId, JobManifest, MediaItem, TaskId};

use crate::context::EngineContext;
use crate::descriptor::EngineDescriptor;
use crate::error::EngineError;
use crate::events::SharedSink;

#[derive(Debug, Clone)]
pub struct ProbeRequest {
    pub url: String,
    pub options: DownloadOptions,
    pub max_items: u32,
}

#[derive(Debug, Clone)]
pub struct ProbeOutcome {
    pub title: String,
    pub manifest: JobManifest,
    pub engine_tool_version: Option<String>,
}

#[derive(Debug, Clone)]
pub struct DownloadRequest {
    pub task_id: TaskId,
    pub job_id: JobId,
    pub url: String,
    pub playlist_url: Option<String>,
    pub playlist_index: Option<u32>,
    pub item_index: u32,
    pub item_count: u32,
    pub title: String,
    pub options: DownloadOptions,
    pub staging_dir: PathBuf,
    pub output_root: PathBuf,
}

#[derive(Debug, Clone, Default)]
pub struct DownloadOutcome {
    /// Engine-reported files. The finalizer still scans staging, because an
    /// engine must not be trusted as the source of truth for file placement.
    pub reported_items: Vec<MediaItem>,
}

#[async_trait]
pub trait Engine: Send + Sync {
    fn descriptor(&self) -> &EngineDescriptor;

    async fn health(&self, context: &EngineContext) -> Result<EngineHealth, EngineError>;

    async fn probe(
        &self,
        request: ProbeRequest,
        context: EngineContext,
        sink: SharedSink,
    ) -> Result<ProbeOutcome, EngineError>;

    async fn download(
        &self,
        request: DownloadRequest,
        context: EngineContext,
        sink: SharedSink,
    ) -> Result<DownloadOutcome, EngineError>;
}
