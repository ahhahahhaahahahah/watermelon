//! API service.
//!
//! Every client request lands here. The service validates input, calls domain
//! and application services, and returns a typed response. It never touches a
//! process or the database directly; all work goes through the core services.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use async_trait::async_trait;
use chrono::Utc;
use tokio::sync::{mpsc, Mutex};
use tokio_util::sync::CancellationToken;
use watermelon_application::{build_job, BuildJobParams};
use watermelon_domain::{
    render_path, AppSettings, CookieBrowser, CookieJarId, Job, JobId, JobSource, JobState,
    LibraryEntryId, OutputRoot, OutputRootId, Profile, ProfileId, SafeRelativePath,
    TemplateContext,
};
use watermelon_ipc::proto::request;
use watermelon_ipc::proto::{
    probe_run_request, response, CookieJarListDto, CookiesCollectRequest, CookiesImportRequest,
    EmptyResponse, ErrorDto, JobDto, JobListDto, LibraryEntryDto, LibraryListDto, LogsDto,
    NamingPreviewDto, NetworkTestRequest, OutputRootDto, OutputRootListDto, ProbeStartedDto,
    ProfileListDto, Request, Response, SnapshotDto, SystemInfoDto, TaskDto, TaskListDto,
    ToolchainListDto,
};
use watermelon_ipc::{CoreEventBus, RequestHandler};
use watermelon_ports::{CoreEvent, EventBus, LogEntry, LogLevel};
use watermelon_toolchain::ToolchainManifest;

use crate::context::CoreContext;
use crate::events::DomainEventBus;
use crate::mapping;
use crate::network::{active_jar_id, ProxyPasswordUpdate};
use crate::probe::ProbeService;
use crate::scheduler::SchedulerCommand;
use crate::services;
use crate::updates::UpdateService;

const SNAPSHOT_JOBS: u32 = 300;
const SNAPSHOT_TASKS: u32 = 300;
const SNAPSHOT_LIBRARY: u32 = 120;

pub struct ApiService {
    context: Arc<CoreContext>,
    scheduler: mpsc::Sender<SchedulerCommand>,
    probes: Arc<ProbeService>,
    bus: Arc<CoreEventBus>,
    domain_bus: Arc<DomainEventBus>,
    updates: Arc<UpdateService>,
    shutdown: CancellationToken,
    idempotency: Mutex<HashMap<String, JobId>>,
    started_at: Instant,
}

impl ApiService {
    pub fn new(
        context: Arc<CoreContext>,
        scheduler: mpsc::Sender<SchedulerCommand>,
        probes: Arc<ProbeService>,
        bus: Arc<CoreEventBus>,
        domain_bus: Arc<DomainEventBus>,
        updates: Arc<UpdateService>,
        shutdown: CancellationToken,
    ) -> Self {
        Self {
            context,
            scheduler,
            probes,
            bus,
            domain_bus,
            updates,
            shutdown,
            idempotency: Mutex::new(HashMap::new()),
            started_at: Instant::now(),
        }
    }

    fn ok(kind: response::Kind) -> Response {
        Response { kind: Some(kind) }
    }

    fn error(code: &str, message: impl Into<String>) -> Response {
        Response {
            kind: Some(response::Kind::Error(ErrorDto {
                code: code.to_string(),
                message: message.into(),
                trace_id: String::new(),
                parameters: Vec::new(),
            })),
        }
    }

    fn empty() -> Response {
        Response {
            kind: Some(response::Kind::Empty(EmptyResponse {})),
        }
    }

    async fn wake(&self) {
        let _ = self.scheduler.send(SchedulerCommand::Wake).await;
    }

    async fn root_paths(&self) -> HashMap<OutputRootId, std::path::PathBuf> {
        self.context
            .output_roots
            .list()
            .await
            .map(|roots| roots.into_iter().map(|root| (root.id, root.path)).collect())
            .unwrap_or_default()
    }

    async fn entry_dto(
        &self,
        entry: &watermelon_domain::LibraryEntry,
        roots: &HashMap<OutputRootId, std::path::PathBuf>,
    ) -> LibraryEntryDto {
        let root = entry
            .artifacts
            .first()
            .and_then(|artifact| roots.get(&artifact.root_id))
            .map(|path| path.as_path());
        mapping::library_entry_to_dto(entry, root)
    }

    async fn jobs_with_progress(&self, jobs: Vec<Job>) -> Vec<JobDto> {
        jobs.iter()
            .map(|job| {
                let progress = self.context.progress.get(job.id);
                mapping::job_to_dto(job, progress.as_ref())
            })
            .collect()
    }

    async fn toolchain_list(&self) -> ToolchainListDto {
        let records = self
            .context
            .toolchain_store
            .list()
            .await
            .unwrap_or_default();
        let active = self
            .context
            .toolchain_store
            .active()
            .await
            .ok()
            .flatten()
            .map(|record| record.set_id);
        let active_state = self.context.active_toolchain().await;
        let sets = records
            .iter()
            .map(|record| {
                let capabilities: Vec<String> = if active
                    .as_deref()
                    .map(|id| id == record.set_id)
                    .unwrap_or(false)
                {
                    active_state
                        .as_ref()
                        .map(|state| {
                            state
                                .capabilities
                                .iter()
                                .map(|c| c.as_str().to_string())
                                .collect()
                        })
                        .unwrap_or_default()
                } else {
                    Vec::new()
                };
                mapping::toolchain_to_dto(record, &capabilities)
            })
            .collect();
        ToolchainListDto {
            sets,
            active_set_id: active.unwrap_or_default(),
        }
    }
}

#[async_trait]
impl RequestHandler for ApiService {
    async fn snapshot(&self) -> Response {
        self.build_snapshot().await
    }

    async fn handle(&self, request: Request) -> Response {
        let Some(kind) = request.kind else {
            return Self::error("protocol.empty_request", "request has no payload");
        };

        match kind {
            request::Kind::SystemSnapshot(_) => self.build_snapshot().await,
            request::Kind::SystemInfo(_) => self.system_info().await,
            request::Kind::SystemShutdown(payload) => {
                if payload.pause_active {
                    let jobs = self.context.store.list_jobs(1000).await.unwrap_or_default();
                    for job in jobs {
                        if job.state.is_active() {
                            let _ = self
                                .scheduler
                                .send(SchedulerCommand::PauseJob(job.id))
                                .await;
                        }
                    }
                }
                let _ = self.scheduler.send(SchedulerCommand::Shutdown).await;
                self.shutdown.cancel();
                Self::empty()
            }
            request::Kind::ProbeRun(payload) => self.probe_run(payload).await,
            request::Kind::ProbeCancel(payload) => {
                let _ = payload;
                Self::empty()
            }
            request::Kind::JobsCreate(payload) => self.jobs_create(payload).await,
            request::Kind::JobsList(payload) => {
                let jobs = self
                    .context
                    .store
                    .list_jobs(payload.limit.clamp(1, 1000))
                    .await
                    .unwrap_or_default();
                let dtos = self.jobs_with_progress(jobs).await;
                Self::ok(response::Kind::Jobs(JobListDto { jobs: dtos }))
            }
            request::Kind::JobsGet(payload) => match payload.job_id.parse::<JobId>() {
                Ok(id) => match self.context.store.get_job(id).await {
                    Ok(Some(job)) => {
                        let progress = self.context.progress.get(job.id);
                        Self::ok(response::Kind::Job(mapping::job_to_dto(
                            &job,
                            progress.as_ref(),
                        )))
                    }
                    Ok(None) => Self::error("job.not_found", "job does not exist"),
                    Err(error) => Self::error("store.error", error.to_string()),
                },
                Err(_) => Self::error("request.invalid_id", "job id is malformed"),
            },
            request::Kind::JobsPause(payload) => {
                self.job_command(payload.job_id, SchedulerCommand::PauseJob)
                    .await
            }
            request::Kind::JobsResume(payload) => {
                self.job_command(payload.job_id, SchedulerCommand::ResumeJob)
                    .await
            }
            request::Kind::JobsCancel(payload) => {
                self.job_command(payload.job_id, SchedulerCommand::CancelJob)
                    .await
            }
            request::Kind::JobsRetryFailed(payload) => {
                self.job_command(payload.job_id, SchedulerCommand::RetryFailed)
                    .await
            }
            request::Kind::JobsRemove(payload) => self.jobs_remove(payload.job_id).await,
            request::Kind::TasksList(payload) => self.tasks_list(payload).await,
            request::Kind::TasksGet(payload) => self.task_get(payload.task_id).await,
            request::Kind::TasksRetry(payload) => match payload.task_id.parse() {
                Ok(id) => {
                    let _ = self.scheduler.send(SchedulerCommand::RetryTask(id)).await;
                    Self::empty()
                }
                Err(_) => Self::error("request.invalid_id", "task id is malformed"),
            },
            request::Kind::TasksCancel(payload) => match payload.task_id.parse() {
                Ok(id) => {
                    let _ = self.scheduler.send(SchedulerCommand::CancelTask(id)).await;
                    Self::empty()
                }
                Err(_) => Self::error("request.invalid_id", "task id is malformed"),
            },
            request::Kind::LibrarySearch(payload) => {
                let entries = self
                    .context
                    .library
                    .search(&payload.query, payload.offset, payload.limit.clamp(1, 500))
                    .await
                    .unwrap_or_default();
                let roots = self.root_paths().await;
                let mut dtos = Vec::with_capacity(entries.len());
                for entry in &entries {
                    dtos.push(self.entry_dto(entry, &roots).await);
                }
                Self::ok(response::Kind::Library(LibraryListDto { entries: dtos }))
            }
            request::Kind::LibraryRecent(payload) => {
                let entries = self
                    .context
                    .library
                    .recent(payload.limit.clamp(1, 500))
                    .await
                    .unwrap_or_default();
                let roots = self.root_paths().await;
                let mut dtos = Vec::with_capacity(entries.len());
                for entry in &entries {
                    dtos.push(self.entry_dto(entry, &roots).await);
                }
                Self::ok(response::Kind::Library(LibraryListDto { entries: dtos }))
            }
            request::Kind::LibraryGet(payload) => match payload.entry_id.parse() {
                Ok(id) => match self.context.library.get(id).await {
                    Ok(Some(entry)) => {
                        let roots = self.root_paths().await;
                        let dto = self.entry_dto(&entry, &roots).await;
                        Self::ok(response::Kind::LibraryEntry(dto))
                    }
                    Ok(None) => Self::error("library.not_found", "entry does not exist"),
                    Err(error) => Self::error("store.error", error.to_string()),
                },
                Err(_) => Self::error("request.invalid_id", "entry id is malformed"),
            },
            request::Kind::LibraryDelete(payload) => {
                self.library_delete(payload.entry_id, payload.delete_files)
                    .await
            }
            request::Kind::LibraryReveal(payload) => {
                self.library_shell(payload.entry_id, true).await
            }
            request::Kind::LibraryOpen(payload) => {
                self.library_shell(payload.entry_id, false).await
            }
            request::Kind::SettingsGet(_) => {
                let settings = self.context.settings_snapshot().await;
                Self::ok(response::Kind::Settings(mapping::settings_to_dto(
                    &settings,
                )))
            }
            request::Kind::SettingsUpdate(payload) => self.settings_update(payload).await,
            request::Kind::ProfilesList(_) => {
                let profiles = self.context.profiles.list().await.unwrap_or_default();
                Self::ok(response::Kind::Profiles(ProfileListDto {
                    profiles: profiles.iter().map(mapping::profile_to_dto).collect(),
                }))
            }
            request::Kind::ProfilesUpsert(payload) => self.profile_upsert(payload).await,
            request::Kind::ProfilesDelete(payload) => {
                match payload.profile_id.parse::<ProfileId>() {
                    Ok(id) => match self.context.profiles.delete(id).await {
                        Ok(()) => Self::empty(),
                        Err(error) => Self::error("store.error", error.to_string()),
                    },
                    Err(_) => Self::error("request.invalid_id", "profile id is malformed"),
                }
            }
            request::Kind::NamingPreview(payload) => {
                let templates = payload
                    .templates
                    .as_ref()
                    .map(mapping::naming_from_dto)
                    .unwrap_or_default();
                let mut context = TemplateContext::new();
                for (key, value) in &payload.fields {
                    context.insert(key.clone(), value.clone());
                }
                context = context.with_index(payload.index.max(1));
                match render_path(&templates.video, &context) {
                    Ok(path) => Self::ok(response::Kind::NamingPreview(NamingPreviewDto {
                        path: path.as_str().to_string(),
                        valid: true,
                        error: String::new(),
                    })),
                    Err(error) => Self::ok(response::Kind::NamingPreview(NamingPreviewDto {
                        path: String::new(),
                        valid: false,
                        error: error.to_string(),
                    })),
                }
            }
            request::Kind::ToolsList(_) => {
                Self::ok(response::Kind::Tools(self.toolchain_list().await))
            }
            request::Kind::ToolsInstall(payload) => self.tools_install(payload.manifest_url).await,
            request::Kind::ToolsActivate(payload) => {
                match services::activate_toolchain(
                    &self.context,
                    &payload.set_id,
                    self.domain_bus.clone(),
                )
                .await
                {
                    Ok(_) => Self::ok(response::Kind::Tools(self.toolchain_list().await)),
                    Err(error) => Self::error("toolchain.activate_failed", error),
                }
            }
            request::Kind::ToolsRemove(payload) => self.tools_remove(&payload.set_id).await,
            request::Kind::ToolsCheck(payload) => self.tools_check(&payload.set_id).await,
            request::Kind::NetworkTest(payload) => self.network_test(payload).await,
            request::Kind::CookiesList(_) => self.cookies_response().await,
            request::Kind::CookiesCollect(payload) => self.cookies_collect(payload).await,
            request::Kind::CookiesImport(payload) => self.cookies_import(payload).await,
            request::Kind::CookiesDelete(payload) => self.cookies_delete(payload.jar_id).await,
            request::Kind::LogsTail(payload) => {
                match self
                    .context
                    .logger
                    .tail(payload.lines.clamp(1, 5000) as usize)
                    .await
                {
                    Ok(lines) => Self::ok(response::Kind::Logs(LogsDto { lines })),
                    Err(error) => Self::error("logs.error", error.to_string()),
                }
            }
            request::Kind::DiagnosticsExport(_) => self.diagnostics().await,
            request::Kind::ShellOpen(payload) => self.shell_open(payload).await,
            request::Kind::OutputRootsList(_) => {
                let roots = self.context.output_roots.list().await.unwrap_or_default();
                Self::ok(response::Kind::OutputRoots(OutputRootListDto {
                    roots: roots
                        .iter()
                        .map(|root| OutputRootDto {
                            id: root.id.to_string(),
                            path: root.path.to_string_lossy().to_string(),
                        })
                        .collect(),
                }))
            }
            request::Kind::OutputRootsAdd(payload) => self.output_root_add(payload.path).await,
            request::Kind::UpdateCheck(_) => {
                let settings = self.context.settings_snapshot().await;
                match self.updates.info(&settings.update_manifest_url).await {
                    Ok(info) => Self::ok(response::Kind::UpdateInfo(info)),
                    Err(error) => Self::error("update.check_failed", error),
                }
            }
            request::Kind::UpdateInstall(payload) => self.update_install(payload.version).await,
        }
    }
}

impl ApiService {
    async fn build_snapshot(&self) -> Response {
        let jobs = self
            .context
            .store
            .list_jobs(SNAPSHOT_JOBS)
            .await
            .unwrap_or_default();
        let job_dtos = self.jobs_with_progress(jobs).await;

        let tasks = self
            .context
            .tasks
            .recent_tasks(SNAPSHOT_TASKS)
            .await
            .unwrap_or_default();
        let sizes = self
            .context
            .library
            .sizes_for_tasks(&tasks.iter().map(|task| task.id).collect::<Vec<_>>())
            .await
            .unwrap_or_default();
        let task_dtos: Vec<TaskDto> = tasks
            .iter()
            .map(|task| mapping::task_to_dto(task, sizes.get(&task.id).copied().unwrap_or(0)))
            .collect();

        let entries = self
            .context
            .library
            .recent(SNAPSHOT_LIBRARY)
            .await
            .unwrap_or_default();
        let roots = self.root_paths().await;
        let mut library = Vec::with_capacity(entries.len());
        for entry in &entries {
            library.push(self.entry_dto(entry, &roots).await);
        }

        let settings = self.context.settings_snapshot().await;
        let profiles = self.context.profiles.list().await.unwrap_or_default();
        let toolchain_records = self
            .context
            .toolchain_store
            .list()
            .await
            .unwrap_or_default();
        let active = self.context.active_toolchain().await;
        let toolchain = active.as_ref().and_then(|state| {
            toolchain_records
                .iter()
                .find(|record| record.set_id == state.set_id)
                .map(|record| {
                    mapping::toolchain_to_dto(
                        record,
                        &state
                            .capabilities
                            .iter()
                            .map(|capability| capability.as_str().to_string())
                            .collect::<Vec<_>>(),
                    )
                })
        });
        let output_roots = self
            .context
            .output_roots
            .list()
            .await
            .unwrap_or_default()
            .iter()
            .map(|root| OutputRootDto {
                id: root.id.to_string(),
                path: root.path.to_string_lossy().to_string(),
            })
            .collect();

        let progress = self
            .context
            .progress
            .snapshot_tasks()
            .iter()
            .map(mapping::task_progress_to_dto)
            .collect();

        Self::ok(response::Kind::Snapshot(SnapshotDto {
            seq: self.bus.current_sequence(),
            jobs: job_dtos,
            tasks: task_dtos,
            library,
            settings: Some(mapping::settings_to_dto(&settings)),
            profiles: profiles.iter().map(mapping::profile_to_dto).collect(),
            toolchain,
            output_roots,
            progress,
        }))
    }

    async fn system_info(&self) -> Response {
        let data_dir = self.context.data_dir.clone();
        let database_path = data_dir.join("watermelon.db");
        let database_size = std::fs::metadata(&database_path)
            .map(|metadata| metadata.len())
            .unwrap_or(0);
        let free_disk = free_space(&self.context, &data_dir).unwrap_or(0);
        let active = self
            .context
            .tasks
            .recent_tasks(2000)
            .await
            .map(|tasks| {
                tasks
                    .iter()
                    .filter(|task| {
                        matches!(
                            task.state,
                            watermelon_domain::TaskState::Running
                                | watermelon_domain::TaskState::Finalizing
                        )
                    })
                    .count() as u32
            })
            .unwrap_or(0);
        let pending = self
            .context
            .tasks
            .recent_tasks(2000)
            .await
            .map(|tasks| {
                tasks
                    .iter()
                    .filter(|task| task.state == watermelon_domain::TaskState::Pending)
                    .count() as u32
            })
            .unwrap_or(0);
        let toolchain_ready = self.context.active_toolchain().await.is_some();

        Self::ok(response::Kind::SystemInfo(SystemInfoDto {
            core_version: env!("CARGO_PKG_VERSION").to_string(),
            protocol_version: "1.0".to_string(),
            os: "Windows 11".to_string(),
            data_dir: data_dir.to_string_lossy().to_string(),
            database_size_bytes: database_size,
            free_disk_bytes: free_disk,
            active_tasks: active,
            pending_tasks: pending,
            toolchain_ready,
        }))
    }

    async fn probe_run(&self, payload: watermelon_ipc::proto::ProbeRunRequest) -> Response {
        let options = payload
            .options
            .as_ref()
            .map(mapping::options_from_dto)
            .unwrap_or_default();
        if let Err(error) = options.validate() {
            return Self::error(error.code(), error.to_string());
        }
        let source = match payload.source {
            Some(probe_run_request::Source::Url(url)) => JobSource::Url { url },
            Some(probe_run_request::Source::Search(search)) => JobSource::Search {
                query: search.query,
                limit: search.limit,
            },
            None => return Self::error("request.invalid_source", "source is missing"),
        };
        if let Err(error) = source.validate() {
            return Self::error(error.code(), error.to_string());
        }
        match self.probes.start(source, options).await {
            Ok(probe_id) => Self::ok(response::Kind::ProbeStarted(ProbeStartedDto {
                probe_id: probe_id.to_string(),
            })),
            Err(error) => Self::error(&error, "probe could not start"),
        }
    }

    async fn jobs_create(&self, payload: watermelon_ipc::proto::JobCreateRequest) -> Response {
        if !payload.request_id.is_empty() {
            if let Some(existing) = self.idempotency.lock().await.get(&payload.request_id) {
                if let Ok(Some(job)) = self.context.store.get_job(*existing).await {
                    let progress = self.context.progress.get(job.id);
                    return Self::ok(response::Kind::Job(mapping::job_to_dto(
                        &job,
                        progress.as_ref(),
                    )));
                }
            }
        }

        let probe_id = match payload.probe_id.parse() {
            Ok(id) => id,
            Err(_) => return Self::error("request.invalid_id", "probe id is malformed"),
        };
        let Some(session) = self.probes.take(probe_id).await else {
            return Self::error("probe.not_found", "probe session expired or does not exist");
        };

        let profile: Profile = if payload.profile_id.is_empty() {
            match services::default_profile(&self.context).await {
                Ok(profile) => profile,
                Err(error) => return Self::error("store.error", error),
            }
        } else {
            let Ok(profile_id) = payload.profile_id.parse::<ProfileId>() else {
                return Self::error("request.invalid_id", "profile id is malformed");
            };
            match self.context.profiles.get(profile_id).await {
                Ok(Some(profile)) => profile,
                Ok(None) => return Self::error("profile.not_found", "profile does not exist"),
                Err(error) => return Self::error("store.error", error.to_string()),
            }
        };

        let options = payload
            .options
            .as_ref()
            .map(mapping::options_from_dto)
            .unwrap_or_else(|| profile.options.clone());

        let title = if payload.title.trim().is_empty() {
            session.title.clone()
        } else {
            payload.title.clone()
        };

        let draft = match build_job(BuildJobParams {
            source: session.source.clone(),
            engine_id: session.engine_id.clone(),
            toolchain_set_id: self
                .context
                .active_toolchain()
                .await
                .map(|state| state.set_id)
                .and_then(|set_id| set_id.parse().ok()),
            profile: &profile,
            options,
            output_root_id: None,
            title,
            probe_manifest: &session.manifest,
            selection: &payload.selection,
            now: Utc::now(),
        }) {
            Ok(draft) => draft,
            Err(error) => return Self::error(error.code(), error.to_string()),
        };

        let mut job = draft.job;
        job.state = JobState::Queued;

        if let Err(error) = self.context.store.insert_job(&job, &draft.manifest).await {
            return Self::error("store.error", error.to_string());
        }
        self.context
            .progress
            .set_job_total(job.id, draft.manifest.total);

        if !payload.request_id.is_empty() {
            self.idempotency
                .lock()
                .await
                .insert(payload.request_id, job.id);
        }

        self.context
            .events
            .publish(CoreEvent::JobChanged(job.clone()));
        self.wake().await;

        let progress = self.context.progress.get(job.id);
        Self::ok(response::Kind::Job(mapping::job_to_dto(
            &job,
            progress.as_ref(),
        )))
    }

    async fn job_command<F>(&self, job_id: String, build: F) -> Response
    where
        F: FnOnce(JobId) -> SchedulerCommand,
    {
        match job_id.parse::<JobId>() {
            Ok(id) => {
                let _ = self.scheduler.send(build(id)).await;
                self.wake().await;
                Self::empty()
            }
            Err(_) => Self::error("request.invalid_id", "job id is malformed"),
        }
    }

    async fn jobs_remove(&self, job_id: String) -> Response {
        let Ok(id) = job_id.parse::<JobId>() else {
            return Self::error("request.invalid_id", "job id is malformed");
        };
        let _ = self.scheduler.send(SchedulerCommand::CancelJob(id)).await;
        tokio::time::sleep(std::time::Duration::from_millis(120)).await;
        if let Err(error) = self.context.store.delete_job(id).await {
            return Self::error("store.error", error.to_string());
        }
        self.context.progress.clear_job(id);
        Self::empty()
    }

    async fn tasks_list(&self, payload: watermelon_ipc::proto::TaskListRequest) -> Response {
        let Ok(job_id) = payload.job_id.parse::<JobId>() else {
            return Self::error("request.invalid_id", "job id is malformed");
        };
        let tasks = self
            .context
            .tasks
            .list_tasks(job_id, payload.offset, payload.limit.clamp(1, 500))
            .await
            .unwrap_or_default();
        let sizes = self
            .context
            .library
            .sizes_for_tasks(&tasks.iter().map(|task| task.id).collect::<Vec<_>>())
            .await
            .unwrap_or_default();
        let total = self
            .context
            .store
            .count_tasks(job_id, &[])
            .await
            .unwrap_or(0);
        let dtos = tasks
            .iter()
            .map(|task| mapping::task_to_dto(task, sizes.get(&task.id).copied().unwrap_or(0)))
            .collect();
        Self::ok(response::Kind::Tasks(TaskListDto { tasks: dtos, total }))
    }

    async fn task_get(&self, task_id: String) -> Response {
        let Ok(id) = task_id.parse() else {
            return Self::error("request.invalid_id", "task id is malformed");
        };
        match self.context.tasks.get_task(id).await {
            Ok(Some(task)) => {
                let sizes = self
                    .context
                    .library
                    .sizes_for_tasks(&[task.id])
                    .await
                    .unwrap_or_default();
                let size = sizes.get(&task.id).copied().unwrap_or(0);
                Self::ok(response::Kind::Task(mapping::task_to_dto(&task, size)))
            }
            Ok(None) => Self::error("task.not_found", "task does not exist"),
            Err(error) => Self::error("store.error", error.to_string()),
        }
    }

    async fn library_delete(&self, entry_id: String, delete_files: bool) -> Response {
        let Ok(id) = entry_id.parse::<LibraryEntryId>() else {
            return Self::error("request.invalid_id", "entry id is malformed");
        };
        let entry = match self.context.library.get(id).await {
            Ok(Some(entry)) => entry,
            Ok(None) => return Self::error("library.not_found", "entry does not exist"),
            Err(error) => return Self::error("store.error", error.to_string()),
        };

        if delete_files {
            let roots = self.root_paths().await;
            for artifact in &entry.artifacts {
                if let Some(root) = roots.get(&artifact.root_id) {
                    let path = root.join(artifact.relative_path.to_path_buf());
                    if let Err(error) = self.context.shell.trash(&path) {
                        self.context.logger.log(
                            LogEntry::new(LogLevel::Warn, "library", "file removal failed")
                                .field("path", path.to_string_lossy().to_string())
                                .field("error", error),
                        );
                    }
                }
            }
        }

        match self.context.library.delete(id).await {
            Ok(()) => Self::empty(),
            Err(error) => Self::error("store.error", error.to_string()),
        }
    }

    async fn library_shell(&self, entry_id: String, reveal: bool) -> Response {
        let Ok(id) = entry_id.parse::<LibraryEntryId>() else {
            return Self::error("request.invalid_id", "entry id is malformed");
        };
        let entry = match self.context.library.get(id).await {
            Ok(Some(entry)) => entry,
            Ok(None) => return Self::error("library.not_found", "entry does not exist"),
            Err(error) => return Self::error("store.error", error.to_string()),
        };
        let Some(primary) = entry.primary_artifact() else {
            return Self::error("library.no_artifact", "entry has no files");
        };
        let roots = self.root_paths().await;
        let Some(root) = roots.get(&primary.root_id) else {
            return Self::error("library.root_missing", "output root is not configured");
        };
        let path = root.join(primary.relative_path.to_path_buf());
        let result = if reveal {
            self.context.shell.reveal(&path)
        } else {
            self.context.shell.open(&path)
        };
        match result {
            Ok(()) => Self::empty(),
            Err(error) => Self::error("shell.failed", error),
        }
    }

    async fn settings_update(
        &self,
        payload: watermelon_ipc::proto::SettingsUpdateRequest,
    ) -> Response {
        let Some(dto) = payload.settings else {
            return Self::error("request.empty_payload", "settings are missing");
        };
        let mut settings: AppSettings = mapping::settings_from_dto(&dto);
        if let Err(error) = settings.validate() {
            return Self::error(error.code(), error.to_string());
        }
        let password = if payload.clear_proxy_password {
            ProxyPasswordUpdate::Clear
        } else if payload.proxy_password.is_empty() {
            ProxyPasswordUpdate::Unchanged
        } else {
            ProxyPasswordUpdate::Set(payload.proxy_password)
        };
        settings.network = match self.context.network.apply(settings.network, password).await {
            Ok(network) => network,
            Err(error) => return Self::error("settings.network", error),
        };
        if let Err(error) = self.context.settings.save(&settings).await {
            return Self::error("store.error", error.to_string());
        }
        let _ = self.context.reload_settings().await;
        self.context.network.notify_changed();
        self.context
            .events
            .publish(CoreEvent::SettingsChanged(settings.clone()));
        Self::ok(response::Kind::Settings(mapping::settings_to_dto(
            &settings,
        )))
    }

    async fn profile_upsert(
        &self,
        payload: watermelon_ipc::proto::ProfileUpsertRequest,
    ) -> Response {
        let Some(dto) = payload.profile else {
            return Self::error("request.empty_payload", "profile is missing");
        };
        let mut profile = match dto.id.parse::<ProfileId>() {
            Ok(id) => match self.context.profiles.get(id).await {
                Ok(Some(existing)) => existing,
                _ => Profile::new(dto.name.clone(), Utc::now()),
            },
            Err(_) => Profile::new(dto.name.clone(), Utc::now()),
        };
        profile.name = dto.name;
        profile.is_default = dto.is_default;
        if let Some(options) = &dto.options {
            profile.options = mapping::options_from_dto(options);
        }
        if let Some(naming) = &dto.naming {
            profile.naming = mapping::naming_from_dto(naming);
        }
        if let Err(error) = profile.options.validate() {
            return Self::error(error.code(), error.to_string());
        }
        if let Err(error) = profile.naming.validate() {
            return Self::error(error.code(), error.to_string());
        }
        match self.context.profiles.upsert(&profile).await {
            Ok(()) => Self::ok(response::Kind::Profiles(ProfileListDto {
                profiles: self
                    .context
                    .profiles
                    .list()
                    .await
                    .unwrap_or_default()
                    .iter()
                    .map(mapping::profile_to_dto)
                    .collect(),
            })),
            Err(error) => Self::error("store.error", error.to_string()),
        }
    }

    async fn tools_install(&self, manifest_url: String) -> Response {
        let settings = self.context.settings_snapshot().await;
        let url = if manifest_url.is_empty() {
            settings.toolchain_manifest_url.clone()
        } else {
            manifest_url
        };
        let context = self.context.clone();
        let bus = self.domain_bus.clone();
        tokio::spawn(async move {
            match services::install_toolchain(&context, &url, bus.clone()).await {
                Ok(record) => {
                    context.logger.log(
                        LogEntry::new(LogLevel::Info, "toolchain", "toolchain installed")
                            .field("set_id", record.set_id),
                    );
                }
                Err(error) => {
                    context.logger.log(
                        LogEntry::new(LogLevel::Error, "toolchain", "toolchain install failed")
                            .field("error", error.clone()),
                    );
                    bus.publish(CoreEvent::ToolchainInstallProgress {
                        stage: "failed".to_string(),
                        component: String::new(),
                        downloaded: 0,
                        total: 0,
                        has_total: false,
                        set_id: String::new(),
                        error: Some(error),
                    });
                }
            }
        });
        Self::empty()
    }

    async fn tools_remove(&self, set_id: &str) -> Response {
        let active = self
            .context
            .toolchain_store
            .active()
            .await
            .ok()
            .flatten()
            .map(|record| record.set_id);
        if active.as_deref() == Some(set_id) {
            return Self::error("toolchain.active", "the active toolchain cannot be removed");
        }
        let referenced = self
            .context
            .toolchain_store
            .referenced_set_ids()
            .await
            .unwrap_or_default();
        if referenced.iter().any(|value| value == set_id) {
            return Self::error(
                "toolchain.referenced",
                "the toolchain is referenced by a job",
            );
        }
        if let Err(error) = self.context.toolchain.remove(set_id) {
            return Self::error("toolchain.remove_failed", error);
        }
        let _ = self.context.toolchain_store.remove(set_id).await;
        Self::ok(response::Kind::Tools(self.toolchain_list().await))
    }

    async fn tools_check(&self, set_id: &str) -> Response {
        let records = self
            .context
            .toolchain_store
            .list()
            .await
            .unwrap_or_default();
        let Some(record) = records.iter().find(|record| record.set_id == set_id) else {
            return Self::error("toolchain.not_found", "toolchain set does not exist");
        };
        let manifest: ToolchainManifest = match serde_json::from_str(&record.manifest_json) {
            Ok(manifest) => manifest,
            Err(error) => return Self::error("toolchain.manifest_invalid", error.to_string()),
        };
        match self
            .context
            .toolchain
            .check_installed(&manifest, set_id)
            .await
        {
            Ok(report) => {
                let _ = self
                    .context
                    .toolchain_store
                    .update_health(set_id, &report.summary())
                    .await;
                Self::ok(response::Kind::Tools(self.toolchain_list().await))
            }
            Err(error) => Self::error("toolchain.check_failed", error),
        }
    }

    async fn network_test(&self, payload: NetworkTestRequest) -> Response {
        let Some(proxy) = payload.proxy.as_ref() else {
            return Self::error("request.empty_payload", "proxy is missing");
        };
        let endpoint = mapping::proxy_endpoint_from_dto(proxy);
        if let Some(endpoint) = &endpoint {
            if let Err(error) = endpoint.validate() {
                return Self::error(error.code(), error.to_string());
            }
        }
        let password = if payload.password.is_empty() {
            None
        } else {
            Some(payload.password.as_str())
        };
        let result = self.context.network.test(endpoint.as_ref(), password).await;
        Self::ok(response::Kind::NetworkTest(mapping::proxy_test_to_dto(
            &result,
        )))
    }

    async fn cookies_response(&self) -> Response {
        let active = active_jar_id(&self.context).await;
        let jars = self.context.network.list().await.unwrap_or_default();
        Self::ok(response::Kind::Cookies(CookieJarListDto {
            jars: jars
                .iter()
                .map(|jar| mapping::cookie_jar_to_dto(jar, active == Some(jar.id)))
                .collect(),
            active_jar_id: active.map(|id| id.to_string()).unwrap_or_default(),
        }))
    }

    async fn cookies_collect(&self, payload: CookiesCollectRequest) -> Response {
        let Some(browser) = CookieBrowser::parse(payload.browser.trim()) else {
            return Self::error("cookies.invalid_browser", "unknown browser");
        };
        let profile = if payload.profile.trim().is_empty() {
            None
        } else {
            Some(payload.profile.trim())
        };
        let capabilities = self
            .context
            .active_toolchain()
            .await
            .map(|state| state.capabilities)
            .unwrap_or_default();
        let Some(engine) = self.context.engines.resolve_for(None, &capabilities) else {
            return Self::error("toolchain.not_ready", "no engine is available");
        };
        if !engine.descriptor().supports_cookies || engine.cookie_browsers().is_empty() {
            return Self::error(
                "cookies.unsupported",
                "the active engine cannot read browser cookies",
            );
        }
        let Some(engine_context) = self
            .context
            .engine_context_for(&engine.descriptor().id, CancellationToken::new())
            .await
        else {
            return Self::error("toolchain.not_ready", "no active toolchain");
        };
        match self
            .context
            .network
            .collect(engine.as_ref(), &engine_context, browser, profile)
            .await
        {
            Ok(_) => self.cookies_response().await,
            Err(error) => Self::error("cookies.collect_failed", error),
        }
    }

    async fn cookies_import(&self, payload: CookiesImportRequest) -> Response {
        if payload.path.trim().is_empty() {
            return Self::error("cookies.invalid_path", "path is empty");
        }
        match self
            .context
            .network
            .import(&self.context.fs, payload.path.trim())
            .await
        {
            Ok(_) => self.cookies_response().await,
            Err(error) => Self::error("cookies.import_failed", error),
        }
    }

    async fn cookies_delete(&self, jar_id: String) -> Response {
        let Ok(id) = jar_id.parse::<CookieJarId>() else {
            return Self::error("request.invalid_id", "cookie jar id is malformed");
        };
        match self.context.network.delete(id).await {
            Ok(()) => self.cookies_response().await,
            Err(error) => Self::error("cookies.delete_failed", error),
        }
    }

    async fn diagnostics(&self) -> Response {
        let settings = self.context.settings_snapshot().await;
        let jobs = self.context.store.list_jobs(1000).await.unwrap_or_default();
        let library = self.context.library.recent(1000).await.unwrap_or_default();
        let toolchain = self
            .context
            .toolchain_store
            .active()
            .await
            .ok()
            .flatten()
            .map(|record| record.set_id);
        let payload = serde_json::json!({
            "core_version": env!("CARGO_PKG_VERSION"),
            "protocol_version": "1.0",
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "data_dir": self.context.data_dir.to_string_lossy(),
            "uptime_seconds": self.started_at.elapsed().as_secs(),
            "jobs": jobs.len(),
            "library_entries": library.len(),
            "active_toolchain": toolchain,
            "settings": settings,
            "schema_version": 1,
        });
        Self::ok(response::Kind::Diagnostics(
            watermelon_ipc::proto::DiagnosticsDto {
                payload: payload.to_string(),
            },
        ))
    }

    async fn shell_open(&self, payload: watermelon_ipc::proto::ShellOpenRequest) -> Response {
        let path = std::path::PathBuf::from(&payload.path);
        let roots = self.root_paths().await;
        let allowed = roots.values().any(|root| {
            path.canonicalize()
                .ok()
                .zip(root.canonicalize().ok())
                .map(|(path, root)| path.starts_with(root))
                .unwrap_or(false)
        });
        if !allowed {
            return Self::error(
                "shell.outside_root",
                "path is outside every configured output root",
            );
        }
        let result = if payload.reveal {
            self.context.shell.reveal(&path)
        } else {
            self.context.shell.open(&path)
        };
        match result {
            Ok(()) => Self::empty(),
            Err(error) => Self::error("shell.failed", error),
        }
    }

    async fn output_root_add(&self, path: String) -> Response {
        let path = std::path::PathBuf::from(&path);
        if !path.is_absolute() {
            return Self::error("output_root.invalid", "path must be absolute");
        }
        if let Err(error) = std::fs::create_dir_all(&path) {
            return Self::error("output_root.invalid", error.to_string());
        }
        let root = OutputRoot {
            id: OutputRootId::new(),
            path,
            created_at: Utc::now(),
        };
        if let Err(error) = self.context.output_roots.upsert(&root).await {
            return Self::error("store.error", error.to_string());
        }
        let roots = self.context.output_roots.list().await.unwrap_or_default();
        Self::ok(response::Kind::OutputRoots(OutputRootListDto {
            roots: roots
                .iter()
                .map(|root| OutputRootDto {
                    id: root.id.to_string(),
                    path: root.path.to_string_lossy().to_string(),
                })
                .collect(),
        }))
    }

    async fn update_install(&self, version: String) -> Response {
        let settings = self.context.settings_snapshot().await;
        let installer = match self
            .updates
            .download(&settings.update_manifest_url, &version)
            .await
        {
            Ok(path) => path,
            Err(error) => return Self::error("update.download_failed", error),
        };
        let _ = self.scheduler.send(SchedulerCommand::Shutdown).await;
        self.shutdown.cancel();
        let result = std::process::Command::new(&installer)
            .arg("/SILENT")
            .spawn();
        match result {
            Ok(_) => Self::empty(),
            Err(error) => Self::error("update.launch_failed", error.to_string()),
        }
    }
}

/// Free space on the volume that contains the given directory.
fn free_space(context: &CoreContext, path: &std::path::Path) -> Option<u64> {
    context.shell.free_space(path)
}

/// Helper used by the UI to validate a relative path without the domain crate.
pub fn validate_relative_path(value: &str) -> bool {
    SafeRelativePath::new(value).is_ok()
}
