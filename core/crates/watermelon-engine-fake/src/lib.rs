//! Fake engine used to exercise the scheduler and finalizer.
//!
//! It produces deterministic files and progress without network access. The
//! engine is compiled into the workspace so the seam between the core and a
//! concrete engine is always tested, not theoretical.

use std::time::Duration;

use async_trait::async_trait;
use chrono::Utc;
use watermelon_domain::{
    EngineHealth, EngineId, JobManifest, MediaItem, TaskProgress, TransferPhase,
};
use watermelon_engine_api::{
    DownloadOutcome, DownloadRequest, Engine, EngineContext, EngineDescriptor, EngineError,
    EngineEvent, ProbeOutcome, ProbeRequest, SharedSink,
};

pub struct FakeEngine {
    descriptor: EngineDescriptor,
}

impl FakeEngine {
    pub fn new() -> Self {
        Self {
            descriptor: EngineDescriptor {
                id: EngineId::new("fake"),
                display_name: "Fake engine".to_string(),
                adapter_version: env!("CARGO_PKG_VERSION").to_string(),
                min_tool_version: "0.0.0".to_string(),
                tested_tool_version: "0.0.0".to_string(),
                required_capabilities: Vec::new(),
                optional_capabilities: Vec::new(),
                supports_probe: true,
                supports_search: true,
                supports_playlists: false,
                supports_subtitles: false,
                supports_thumbnails: false,
                supports_audio_extraction: false,
                supports_live: false,
                supports_cookies: false,
                supports_resume: false,
            },
        }
    }
}

impl Default for FakeEngine {
    fn default() -> Self {
        Self::new()
    }
}

fn item(index: u32, url: &str) -> MediaItem {
    MediaItem {
        index,
        source_id: format!("fake-{index}"),
        url: url.to_string(),
        playlist_url: None,
        playlist_index: None,
        title: format!("Fake item {index}"),
        uploader: Some("Fake uploader".to_string()),
        duration_seconds: Some(60),
        thumbnail_url: None,
        already_downloaded: false,
        video_heights: Vec::new(),
    }
}

#[async_trait]
impl Engine for FakeEngine {
    fn descriptor(&self) -> &EngineDescriptor {
        &self.descriptor
    }

    async fn health(&self, _context: &EngineContext) -> Result<EngineHealth, EngineError> {
        Ok(EngineHealth {
            healthy: true,
            version: Some("0.0.0".to_string()),
            message: None,
        })
    }

    async fn probe(
        &self,
        request: ProbeRequest,
        _context: EngineContext,
        sink: SharedSink,
    ) -> Result<ProbeOutcome, EngineError> {
        let single = item(0, &request.source.display());
        sink.emit(EngineEvent::ProbeItem {
            item: single.clone(),
            received: 1,
            total_hint: Some(1),
        });
        Ok(ProbeOutcome {
            title: "Fake source".to_string(),
            manifest: JobManifest {
                items: vec![single],
                total: 1,
                truncated: false,
            },
            engine_tool_version: None,
        })
    }

    async fn download(
        &self,
        request: DownloadRequest,
        context: EngineContext,
        sink: SharedSink,
    ) -> Result<DownloadOutcome, EngineError> {
        let total: u64 = 1024;
        for step in 0..=4u64 {
            if context.cancel.is_cancelled() {
                return Err(EngineError::canceled());
            }
            let downloaded = total * step / 4;
            sink.emit(EngineEvent::Progress(TaskProgress {
                task_id: request.task_id,
                job_id: request.job_id,
                phase: TransferPhase::Downloading,
                item_index: request.item_index,
                item_count: request.item_count,
                downloaded_bytes: Some(downloaded),
                total_bytes: Some(total),
                total_is_estimate: false,
                speed_bytes_per_second: Some(total),
                eta_seconds: Some(4 - step),
                message: None,
                updated_at: Utc::now(),
            }));
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        let file_name = format!("{}.mp4", request.task_id);
        let path = request.staging_dir.join(file_name);
        context
            .fs
            .write_bytes(&path, b"fake artifact")
            .await
            .map_err(|error| {
                EngineError::new(
                    watermelon_domain::EngineErrorKind::PathInvalid,
                    error.to_string(),
                )
            })?;

        Ok(DownloadOutcome::default())
    }
}
