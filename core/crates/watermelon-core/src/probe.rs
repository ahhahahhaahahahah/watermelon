//! Probe service.
//!
//! A probe resolves a URL into a manifest. Results stream to the client as
//! events; the finished session is kept in memory and referenced by id when the
//! client creates a job, so a large channel is never sent back over the wire.

use std::collections::HashMap;
use std::sync::Arc;

use crate::context::CoreContext;
use chrono::{DateTime, Duration, Utc};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;
use watermelon_domain::{DownloadOptions, EngineId, JobManifest, JobSource, ProbeId};
use watermelon_engine_api::{EngineEvent, EventSink, ProbeRequest, ResolvedCookies, SharedSink};
use watermelon_ports::{CoreEvent, CoreWarning, EventBus, LogEntry, LogLevel, ProbeEvent};

const SESSION_TTL_MINUTES: i64 = 60;

#[derive(Clone)]
pub struct ProbeSession {
    pub id: ProbeId,
    pub engine_id: EngineId,
    pub source: JobSource,
    pub title: String,
    pub manifest: JobManifest,
    /// Toolchain set that produced the manifest. A job created from this
    /// session keeps the set, so an update of the active set never changes the
    /// tools it runs on.
    pub toolchain_set_id: Option<String>,
    pub created_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
}

pub struct ProbeService {
    sessions: Arc<Mutex<HashMap<ProbeId, ProbeSession>>>,
    context: Arc<CoreContext>,
}

impl ProbeService {
    pub fn new(context: Arc<CoreContext>) -> Self {
        Self {
            sessions: Arc::new(Mutex::new(HashMap::new())),
            context,
        }
    }

    /// Starts a probe in the background and returns its id immediately.
    pub async fn start(
        &self,
        source: JobSource,
        options: DownloadOptions,
    ) -> Result<ProbeId, String> {
        let settings = self.context.settings_snapshot().await;
        let toolchain = self.context.active_toolchain().await;
        let capabilities = toolchain
            .as_ref()
            .map(|state| state.capabilities.clone())
            .unwrap_or_default();
        let engine = self
            .context
            .engines
            .resolve_for(None, &capabilities)
            .ok_or_else(|| "engine.not_available".to_string())?;
        if matches!(source, JobSource::Search { .. }) && !engine.descriptor().supports_search {
            return Err("engine.unsupported_source".to_string());
        }

        let probe_id = ProbeId::new();
        let cancel = CancellationToken::new();
        let context = self.context.clone();
        let engine_id = engine.descriptor().id.clone();
        let request = ProbeRequest {
            source: source.clone(),
            options,
            max_items: settings.probe_max_items,
        };

        let sessions = self.sessions.clone();
        let events = self.context.events.clone();
        let logger = self.context.logger.clone();

        tokio::spawn(async move {
            let sink = ProbeSink {
                probe_id,
                events: events.clone(),
            };
            let shared: SharedSink = Arc::new(sink);

            let engine_context = match context
                .engine_context_with_network_for(&engine_id, toolchain.as_ref(), cancel)
                .await
            {
                Ok(engine_context) => engine_context,
                Err(error) => {
                    events.publish(CoreEvent::Probe(ProbeEvent::Finished {
                        probe_id,
                        title: String::new(),
                        total: 0,
                        truncated: false,
                        error: Some(CoreWarning {
                            code: "toolchain.not_ready".to_string(),
                            message: error.to_string(),
                        }),
                    }));
                    return;
                }
            };

            let cookie_session = engine_context.cookies.clone();
            match engine.probe(request, engine_context, shared).await {
                Ok(outcome) => {
                    persist_cookies(context.as_ref(), &cookie_session).await;
                    let now = Utc::now();
                    let session = ProbeSession {
                        id: probe_id,
                        engine_id,
                        source,
                        title: outcome.title.clone(),
                        manifest: outcome.manifest.clone(),
                        toolchain_set_id: toolchain.as_ref().map(|state| state.set_id.clone()),
                        created_at: now,
                        expires_at: now + Duration::minutes(SESSION_TTL_MINUTES),
                    };
                    sessions.lock().await.insert(probe_id, session);
                    events.publish(CoreEvent::Probe(ProbeEvent::Finished {
                        probe_id,
                        title: outcome.title,
                        total: outcome.manifest.total,
                        truncated: outcome.manifest.truncated,
                        error: None,
                    }));
                }
                Err(error) => {
                    persist_cookies(context.as_ref(), &cookie_session).await;
                    logger.log(
                        LogEntry::new(LogLevel::Warn, "probe", "probe failed")
                            .field("probe_id", probe_id.to_string())
                            .field("kind", error.kind().as_str())
                            .field("message", error.info.message.clone())
                            .field("detail", error.info.detail.clone().unwrap_or_default()),
                    );
                    events.publish(CoreEvent::Probe(ProbeEvent::Finished {
                        probe_id,
                        title: String::new(),
                        total: 0,
                        truncated: false,
                        error: Some(CoreWarning {
                            code: error.kind().as_str().to_string(),
                            message: error.info.message,
                        }),
                    }));
                }
            }
        });

        Ok(probe_id)
    }

    /// Takes a finished session. Expired sessions are rejected and removed.
    pub async fn take(&self, id: ProbeId) -> Option<ProbeSession> {
        let mut sessions = self.sessions.lock().await;
        let session = sessions.get(&id).cloned()?;
        if session.expires_at < Utc::now() {
            sessions.remove(&id);
            return None;
        }
        sessions.remove(&id);
        Some(session)
    }

    /// Drops expired sessions.
    pub async fn cleanup(&self) {
        let now = Utc::now();
        let mut sessions = self.sessions.lock().await;
        sessions.retain(|_, session| session.expires_at >= now);
    }
}

/// Writes cookie rotation produced by a probe back to the jar it came from.
async fn persist_cookies(context: &CoreContext, cookies: &Option<ResolvedCookies>) {
    let Some(cookies) = cookies else {
        return;
    };
    if let Err(error) = context.network.persist_materialized(cookies).await {
        context.logger.log(
            LogEntry::new(LogLevel::Warn, "network", "cookie jar refresh failed")
                .field("error", error),
        );
    }
}

struct ProbeSink {
    probe_id: ProbeId,
    events: Arc<dyn EventBus>,
}

impl EventSink for ProbeSink {
    fn emit(&self, event: EngineEvent) {
        match event {
            EngineEvent::ProbeItem {
                item,
                received,
                total_hint,
            } => {
                self.events.publish(CoreEvent::Probe(ProbeEvent::Item {
                    probe_id: self.probe_id,
                    item,
                    received,
                    total_hint,
                }));
            }
            EngineEvent::ProbeProgress {
                received,
                total_hint,
            } => {
                self.events.publish(CoreEvent::Probe(ProbeEvent::Progress {
                    probe_id: self.probe_id,
                    received,
                    total_hint,
                }));
            }
            _ => {}
        }
    }
}
