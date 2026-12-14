//! yt-dlp adapter implementation.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use serde_json::Value;
use tokio_util::sync::CancellationToken;
use watermelon_domain::{
    Capability, CookieBrowser, EngineErrorKind, EngineHealth, EngineId, JobManifest, MediaItem,
};
use watermelon_engine_api::{
    DownloadOutcome, DownloadRequest, Engine, EngineContext, EngineDescriptor, EngineError,
    EngineEvent, ProbeOutcome, ProbeRequest, SharedSink,
};
use watermelon_ports::{ProcessResult, ProcessSpec, StreamKind};

use crate::args;
use crate::cookies;
use crate::error_map;
use crate::probe;
use crate::progress;

const STDERR_TAIL_LINES: usize = 80;

/// A single probe or download entry can describe dozens of formats, and
/// `--dump-single-json` prints the whole document on one line. The generic line
/// limit is far too small for that, so yt-dlp calls get a larger one.
const MAX_JSON_LINE_BYTES: usize = 32 * 1024 * 1024;

/// yt-dlp version the adapter is validated against.
///
/// The toolchain resolves the newest published release at install time, so an
/// installed version can be newer. A version below `MIN_TOOL_VERSION` is
/// rejected and a newer one is reported as untested instead of silently
/// changing behavior.
const MIN_TOOL_VERSION: &str = "2026.12.06";
const TESTED_TOOL_VERSION: &str = "2026.12.06";

pub struct YtDlpEngine {
    descriptor: EngineDescriptor,
}

impl YtDlpEngine {
    pub fn new() -> Self {
        Self {
            descriptor: EngineDescriptor {
                id: EngineId::new("yt-dlp"),
                display_name: "yt-dlp".to_string(),
                adapter_version: env!("CARGO_PKG_VERSION").to_string(),
                min_tool_version: MIN_TOOL_VERSION.to_string(),
                tested_tool_version: TESTED_TOOL_VERSION.to_string(),
                required_capabilities: vec![
                    Capability::Python,
                    Capability::YtDlp,
                    Capability::Ffmpeg,
                    Capability::Ffprobe,
                    Capability::Deno,
                    Capability::Ejs,
                ],
                optional_capabilities: vec![
                    Capability::Aria2c,
                    Capability::CurlCffi,
                    Capability::Mutagen,
                ],
                supports_probe: true,
                supports_search: true,
                supports_playlists: true,
                supports_subtitles: true,
                supports_thumbnails: true,
                supports_audio_extraction: true,
                supports_live: false,
                supports_cookies: true,
                supports_resume: true,
            },
        }
    }

    fn spec(
        &self,
        context: &EngineContext,
        arguments: Vec<String>,
        cwd: &std::path::Path,
    ) -> ProcessSpec {
        let mut spec = ProcessSpec::new(context.paths.venv_python.clone(), cwd)
            .args(arguments)
            .env("PATH", context.paths.path_value())
            .env("PYTHONNOUSERSITE", "1")
            .env("PYTHONUTF8", "1")
            .env("PYTHONIOENCODING", "utf-8")
            .with_max_line_bytes(MAX_JSON_LINE_BYTES);
        for (key, value) in context.network.proxy_environment() {
            match value {
                Some(value) => spec = spec.env(key, value),
                None => spec = spec.env_remove(key),
            }
        }
        spec
    }
}

impl Default for YtDlpEngine {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Engine for YtDlpEngine {
    fn descriptor(&self) -> &EngineDescriptor {
        &self.descriptor
    }

    async fn health(&self, context: &EngineContext) -> Result<EngineHealth, EngineError> {
        let mut arguments = vec!["-m".to_string(), "yt_dlp".to_string()];
        arguments.push("--version".to_string());
        let spec = self.spec(context, arguments, &context.data_dir);
        let output = tokio::time::timeout(
            std::time::Duration::from_secs(60),
            context.process.run_capture(spec, CancellationToken::new()),
        )
        .await;

        match output {
            Ok(Ok(captured)) if captured.exit_code == Some(0) => Ok(EngineHealth {
                healthy: true,
                version: Some(captured.stdout.trim().to_string()),
                message: None,
            }),
            Ok(Ok(captured)) => Ok(EngineHealth {
                healthy: false,
                version: None,
                message: Some(captured.stderr.trim().to_string()),
            }),
            Ok(Err(error)) => Ok(EngineHealth {
                healthy: false,
                version: None,
                message: Some(error.to_string()),
            }),
            Err(_) => Ok(EngineHealth {
                healthy: false,
                version: None,
                message: Some("health check timed out".to_string()),
            }),
        }
    }

    async fn probe(
        &self,
        request: ProbeRequest,
        context: EngineContext,
        sink: SharedSink,
    ) -> Result<ProbeOutcome, EngineError> {
        let cwd = context.data_dir.clone();
        let container_args = args::probe_container_args(&context, &request);
        let spec = self.spec(&context, container_args, &cwd);

        let container_output = tokio::time::timeout(
            std::time::Duration::from_secs(300),
            context.process.run_capture(spec, context.cancel.clone()),
        )
        .await
        .map_err(|_| {
            EngineError::new(
                EngineErrorKind::Network,
                "probe timed out while resolving the source",
            )
        })??;

        if container_output.canceled {
            return Err(EngineError::canceled());
        }
        if container_output.exit_code != Some(0) {
            return Err(error_map::classify(
                &container_output.stderr,
                container_output.exit_code,
            ));
        }

        let container_json: Value =
            serde_json::from_str(container_output.stdout.trim()).map_err(|error| {
                EngineError::new(
                    EngineErrorKind::Unknown,
                    "yt-dlp returned an unreadable probe document",
                )
                .with_detail(error.to_string())
            })?;

        let container = probe::parse_container(&container_json, &request.source.display());

        if !container.is_playlist {
            let single = container.single.ok_or_else(|| {
                EngineError::new(EngineErrorKind::Unknown, "probe returned no media item")
            })?;
            let item = probe::parse_entry(&single, 0, &request.source.display(), false)
                .ok_or_else(|| {
                    EngineError::new(
                        EngineErrorKind::UnsupportedUrl,
                        "the source did not yield a downloadable item",
                    )
                })?;
            sink.emit(EngineEvent::ProbeItem {
                item: item.clone(),
                received: 1,
                total_hint: Some(1),
            });
            return Ok(ProbeOutcome {
                title: container.title,
                manifest: JobManifest {
                    items: vec![item],
                    total: 1,
                    truncated: false,
                },
                engine_tool_version: None,
            });
        }

        let stream_args = args::probe_stream_args(&context, &request);
        let spec = self.spec(&context, stream_args, &cwd);

        let items: Arc<Mutex<Vec<MediaItem>>> = Arc::new(Mutex::new(Vec::new()));
        let stderr_tail: Arc<Mutex<VecDeque<String>>> =
            Arc::new(Mutex::new(VecDeque::with_capacity(STDERR_TAIL_LINES)));
        let received = Arc::new(std::sync::atomic::AtomicU64::new(0));

        let items_sink = items.clone();
        let tail_sink = stderr_tail.clone();
        let received_sink = received.clone();
        let total_hint = container.total_hint;
        let source_url = request.source.display();
        let event_sink = sink.clone();

        let line_sink: watermelon_ports::LineSink = Arc::new(move |stream, line| match stream {
            StreamKind::Stderr => {
                // The lock is never held across an await here, so a short
                // critical section keeps every stderr line instead of dropping
                // the tail that classifies a failure.
                let mut tail = match tail_sink.lock() {
                    Ok(guard) => guard,
                    Err(poisoned) => poisoned.into_inner(),
                };
                if tail.len() == STDERR_TAIL_LINES {
                    tail.pop_front();
                }
                tail.push_back(line);
            }
            StreamKind::Stdout => {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    return;
                }
                let Ok(value) = serde_json::from_str::<Value>(trimmed) else {
                    return;
                };
                let item = {
                    let mut guard = match items_sink.lock() {
                        Ok(guard) => guard,
                        Err(poisoned) => poisoned.into_inner(),
                    };
                    let index = guard.len() as u32;
                    match probe::parse_entry(&value, index, &source_url, false) {
                        Some(item) => {
                            guard.push(item.clone());
                            item
                        }
                        None => return,
                    }
                };
                let count = received_sink.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                event_sink.emit(EngineEvent::ProbeItem {
                    item,
                    received: count,
                    total_hint,
                });
            }
        });

        let result: ProcessResult = context
            .process
            .run_streaming(spec, context.cancel.clone(), line_sink)
            .await?;

        if result.canceled {
            return Err(EngineError::canceled());
        }
        if result.exit_code != Some(0) {
            let tail = {
                let tail = match stderr_tail.lock() {
                    Ok(guard) => guard,
                    Err(poisoned) => poisoned.into_inner(),
                };
                tail.iter().cloned().collect::<Vec<_>>().join("\n")
            };
            return Err(error_map::classify(&tail, result.exit_code));
        }

        let mut collected = {
            let items = match items.lock() {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
            items.clone()
        };
        if collected.is_empty() {
            if let Some(first) = container.first_entry {
                if let Some(item) = probe::parse_entry(&first, 0, &request.source.display(), false)
                {
                    collected.push(item);
                }
            }
        }
        if collected.is_empty() {
            return Err(EngineError::new(
                EngineErrorKind::UnsupportedUrl,
                "the source did not yield any downloadable items",
            ));
        }

        // The container probe is deliberately limited to one entry, so its
        // hint can be smaller than what the streaming probe actually found.
        // The discovered count is authoritative; a larger hint only signals
        // that the manifest was truncated.
        let discovered = collected.len() as u64;
        let total = container
            .total_hint
            .map(|hint| hint.max(discovered))
            .unwrap_or(discovered);
        let truncated = total > discovered;
        Ok(ProbeOutcome {
            title: container.title,
            manifest: JobManifest {
                total,
                truncated,
                items: collected,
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
        let arguments = args::download_args(&context, &request);
        let spec = self.spec(&context, arguments, &request.staging_dir);
        let stderr_tail: Arc<Mutex<VecDeque<String>>> =
            Arc::new(Mutex::new(VecDeque::with_capacity(STDERR_TAIL_LINES)));

        let tail_sink = stderr_tail.clone();
        let progress_request = request.clone();
        let progress_sink = sink.clone();
        let line_sink: watermelon_ports::LineSink = Arc::new(move |stream, line| match stream {
            StreamKind::Stdout => {
                progress::handle_line(&line, &progress_request, &progress_sink);
            }
            StreamKind::Stderr => {
                // Keep every line. A skipped lock would drop the tail that the
                // classifier uses to tell a network error from a missing tool.
                let mut tail = match tail_sink.lock() {
                    Ok(guard) => guard,
                    Err(poisoned) => poisoned.into_inner(),
                };
                if tail.len() == STDERR_TAIL_LINES {
                    tail.pop_front();
                }
                tail.push_back(line);
            }
        });

        let result = context
            .process
            .run_streaming(spec, context.cancel.clone(), line_sink)
            .await?;

        if result.canceled {
            return Err(EngineError::canceled());
        }
        if result.exit_code != Some(0) {
            let tail = {
                let tail = match stderr_tail.lock() {
                    Ok(guard) => guard,
                    Err(poisoned) => poisoned.into_inner(),
                };
                tail.iter().cloned().collect::<Vec<_>>().join("\n")
            };
            return Err(error_map::classify(&tail, result.exit_code));
        }

        Ok(DownloadOutcome::default())
    }

    fn cookie_browsers(&self) -> Vec<CookieBrowser> {
        CookieBrowser::ALL.to_vec()
    }

    async fn extract_cookies(
        &self,
        browser: CookieBrowser,
        profile: Option<&str>,
        context: &EngineContext,
    ) -> Result<String, EngineError> {
        cookies::extract(context, browser, profile).await
    }
}
