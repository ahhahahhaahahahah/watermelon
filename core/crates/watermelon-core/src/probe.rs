//! Probe service.
//!
//! A probe resolves a URL into a manifest. Results stream to the client as
//! events; the finished session is kept in memory and referenced by id when the
//! client creates a job, so a large channel is never sent back over the wire.
//!
//! A quick download uses the same probe engine but consumes the session inside
//! the core: the session is never inserted into the shared map, so a background
//! download does not leave an unreachable session behind.

use std::collections::HashMap;
use std::sync::Arc;

use chrono::{DateTime, Duration, Utc};
use tokio::sync::{oneshot, Mutex};
use tokio_util::sync::CancellationToken;
use watermelon_domain::{
    DownloadOptions, EngineErrorKind, EngineId, JobManifest, JobSource, ProbeId,
};
use watermelon_engine_api::{
    Engine, EngineContext, EngineEvent, EventSink, ProbeOutcome, ProbeRequest, ResolvedCookies,
    SharedSink,
};
use watermelon_ports::{CoreEvent, CoreWarning, EventBus, LogEntry, LogLevel, ProbeEvent};

use crate::context::{CoreContext, ToolchainState};

const SESSION_TTL_MINUTES: i64 = 60;

/// Upper bound on sessions kept for the add flow. A client that probes many
/// sources without creating a job must not grow the map without limit.
const MAX_SESSIONS: usize = 64;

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
    cancellations: Arc<Mutex<HashMap<ProbeId, CancellationToken>>>,
    context: Arc<CoreContext>,
}

impl ProbeService {
    pub fn new(context: Arc<CoreContext>) -> Self {
        Self {
            sessions: Arc::new(Mutex::new(HashMap::new())),
            cancellations: Arc::new(Mutex::new(HashMap::new())),
            context,
        }
    }

    /// Starts a probe in the background and returns its id immediately.
    pub async fn start(
        &self,
        source: JobSource,
        options: DownloadOptions,
    ) -> Result<ProbeId, String> {
        self.spawn(source, options, true, None).await
    }

    /// Starts a probe whose session is delivered to the caller instead of the
    /// shared map. Used by quick download, where the core creates the job.
    pub async fn start_for_job(
        &self,
        source: JobSource,
        options: DownloadOptions,
    ) -> Result<
        (
            ProbeId,
            oneshot::Receiver<Result<ProbeSession, CoreWarning>>,
        ),
        String,
    > {
        let (sender, receiver) = oneshot::channel();
        let probe_id = self.spawn(source, options, false, Some(sender)).await?;
        Ok((probe_id, receiver))
    }

    async fn spawn(
        &self,
        source: JobSource,
        options: DownloadOptions,
        store_session: bool,
        completion: Option<oneshot::Sender<Result<ProbeSession, CoreWarning>>>,
    ) -> Result<ProbeId, String> {
        self.cleanup().await;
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
        self.cancellations
            .lock()
            .await
            .insert(probe_id, cancel.clone());

        let context = self.context.clone();
        let engine_id = engine.descriptor().id.clone();
        let request = ProbeRequest {
            source: source.clone(),
            options,
        };
        let toolchain_set_id = toolchain.as_ref().map(|state| state.set_id.clone());

        let sessions = self.sessions.clone();
        let cancellations = self.cancellations.clone();
        let events = self.context.events.clone();
        let logger = self.context.logger.clone();

        tokio::spawn(async move {
            let sink = ProbeSink {
                probe_id,
                events: events.clone(),
            };
            let shared: SharedSink = Arc::new(sink);

            let result = match context
                .engine_context_with_network_for(&engine_id, toolchain.as_ref(), cancel.clone())
                .await
            {
                Ok(engine_context) => {
                    match probe_with_retry(
                        context.as_ref(),
                        engine.as_ref(),
                        toolchain.as_ref(),
                        &engine_id,
                        &request,
                        &shared,
                        cancel.clone(),
                        engine_context,
                    )
                    .await
                    {
                        Ok(outcome) => {
                            let now = Utc::now();
                            let session = ProbeSession {
                                id: probe_id,
                                engine_id,
                                source,
                                title: outcome.title.clone(),
                                manifest: outcome.manifest.clone(),
                                toolchain_set_id,
                                created_at: now,
                                expires_at: now + Duration::minutes(SESSION_TTL_MINUTES),
                            };
                            events.publish(CoreEvent::Probe(ProbeEvent::Finished {
                                probe_id,
                                title: outcome.title,
                                total: outcome.manifest.total,
                                truncated: outcome.manifest.truncated,
                                error: None,
                            }));
                            Ok(session)
                        }
                        Err(error) => {
                            logger.log(
                                LogEntry::new(LogLevel::Warn, "probe", "probe failed")
                                    .field("probe_id", probe_id.to_string())
                                    .field("kind", error.kind().as_str())
                                    .field("message", error.info.message.clone())
                                    .field("detail", error.info.detail.clone().unwrap_or_default()),
                            );
                            let warning = CoreWarning {
                                code: error.kind().as_str().to_string(),
                                message: error.info.message,
                            };
                            events.publish(CoreEvent::Probe(ProbeEvent::Finished {
                                probe_id,
                                title: String::new(),
                                total: 0,
                                truncated: false,
                                error: Some(warning.clone()),
                            }));
                            Err(warning)
                        }
                    }
                }
                Err(error) => {
                    let warning = CoreWarning {
                        code: "toolchain.not_ready".to_string(),
                        message: error.to_string(),
                    };
                    events.publish(CoreEvent::Probe(ProbeEvent::Finished {
                        probe_id,
                        title: String::new(),
                        total: 0,
                        truncated: false,
                        error: Some(warning.clone()),
                    }));
                    Err(warning)
                }
            };

            cancellations.lock().await.remove(&probe_id);
            match result {
                Ok(session) => {
                    if store_session {
                        sessions.lock().await.insert(probe_id, session);
                    } else if let Some(sender) = completion {
                        let _ = sender.send(Ok(session));
                    }
                }
                Err(warning) => {
                    if let Some(sender) = completion {
                        let _ = sender.send(Err(warning));
                    }
                }
            }
        });

        Ok(probe_id)
    }

    /// Cancels a running probe.
    pub async fn cancel(&self, id: ProbeId) {
        if let Some(token) = self.cancellations.lock().await.remove(&id) {
            token.cancel();
        }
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

    /// Returns a claimed session when job creation failed validation.
    ///
    /// A probe can take a long time; a malformed option or an unknown profile
    /// must not force the user to resolve the source again.
    pub async fn restore(&self, session: ProbeSession) {
        if session.expires_at < Utc::now() {
            return;
        }
        let mut sessions = self.sessions.lock().await;
        sessions.insert(session.id, session);
        while sessions.len() > MAX_SESSIONS {
            let oldest = sessions
                .iter()
                .min_by_key(|(_, value)| value.created_at)
                .map(|(id, _)| *id);
            match oldest {
                Some(id) => {
                    sessions.remove(&id);
                }
                None => break,
            }
        }
    }

    /// Drops expired sessions and bounds the number of stored ones.
    pub async fn cleanup(&self) {
        let now = Utc::now();
        let mut sessions = self.sessions.lock().await;
        sessions.retain(|_, session| session.expires_at >= now);
        while sessions.len() > MAX_SESSIONS {
            let oldest = sessions
                .iter()
                .min_by_key(|(_, session)| session.created_at)
                .map(|(id, _)| *id);
            match oldest {
                Some(id) => {
                    sessions.remove(&id);
                }
                None => break,
            }
        }
    }
}

/// Runs a probe and repeats it once after refreshing rejected cookies.
///
/// A browser jar can be rejected when the site rotated its session while the
/// stored copy was in use. The browser profile is the only authority on the
/// current cookies, so the jar is re-read in place and the engine gets a new
/// context with the fresh file. The retry is bounded: a second rejection is a
/// real authentication failure and reaches the user.
#[allow(clippy::too_many_arguments)]
async fn probe_with_retry(
    context: &CoreContext,
    engine: &dyn Engine,
    toolchain: Option<&ToolchainState>,
    engine_id: &EngineId,
    request: &ProbeRequest,
    sink: &SharedSink,
    cancel: CancellationToken,
    mut engine_context: EngineContext,
) -> Result<ProbeOutcome, watermelon_engine_api::EngineError> {
    let mut retried = false;
    loop {
        let refresh_context = engine_context.clone();
        let cookie_session = engine_context.cookies.clone();
        let result = engine
            .probe(request.clone(), engine_context, sink.clone())
            .await;
        persist_cookies(context, &cookie_session).await;

        let rejected = result
            .as_ref()
            .err()
            .map(|error| {
                matches!(
                    error.kind(),
                    EngineErrorKind::Authentication | EngineErrorKind::Cookies
                )
            })
            .unwrap_or(false);
        if retried || !rejected {
            return result;
        }
        let Some(jar_id) = cookie_session.as_ref().and_then(|cookies| cookies.jar_id()) else {
            return result;
        };
        match context
            .network
            .refresh(engine, &refresh_context, jar_id)
            .await
        {
            Ok(true) => {}
            Ok(false) => return result,
            Err(error) => {
                context.logger.log(
                    LogEntry::new(LogLevel::Warn, "network", "cookie jar refresh failed")
                        .field("error", error),
                );
                return result;
            }
        }
        engine_context = match context
            .engine_context_with_network_for(engine_id, toolchain, cancel.clone())
            .await
        {
            Ok(value) => value,
            Err(_) => return result,
        };
        retried = true;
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
