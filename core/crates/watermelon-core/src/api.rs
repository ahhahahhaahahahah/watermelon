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
use tokio::sync::{mpsc, oneshot, Mutex};
use tokio_util::sync::CancellationToken;
use watermelon_application::{build_job, BuildJobParams};
use watermelon_domain::{
    render_path, AppSettings, CookieBrowser, CookieJarId, DownloadOptions, ErrorInfo, Job, JobId,
    JobManifest, JobSource, JobState, LibraryEntry, LibraryEntryId, OutputRoot, OutputRootId,
    ProbeId, Profile, ProfileId, Quality, SponsorBlockMode, Task, TaskId, TemplateContext,
};
use watermelon_ipc::proto::request;
use watermelon_ipc::proto::{
    probe_run_request, response, CookieJarListDto, CookiesCollectRequest, CookiesImportRequest,
    EmptyResponse, ErrorDto, JobDto, JobListDto, LibraryEntryDto, LibraryListDto, LogsDto,
    NamingPreviewDto, NetworkTestRequest, OutputRootDto, ProbeStartedDto, ProfileListDto,
    QuickDownloadRequest, QuickDownloadStartedDto, Request, Response, SnapshotDto, SystemInfoDto,
    TaskDto, TaskListDto, ToolchainListDto,
};
use watermelon_ipc::{CoreEventBus, RequestHandler};
use watermelon_ports::{CoreEvent, LogEntry, LogLevel};
use watermelon_toolchain::ToolchainManifest;

use crate::context::CoreContext;
use crate::mapping;
use crate::network::{active_jar_id, ProxyPasswordUpdate};
use crate::probe::{ProbeService, ProbeSession};
use crate::scheduler::SchedulerCommand;
use crate::services;
use crate::update_coordinator::UpdateCoordinator;

const SNAPSHOT_JOBS: u32 = 300;
const SNAPSHOT_TASKS: u32 = 300;
const SNAPSHOT_LIBRARY: u32 = 120;

pub struct ApiService {
    context: Arc<CoreContext>,
    scheduler: mpsc::Sender<SchedulerCommand>,
    probes: Arc<ProbeService>,
    bus: Arc<CoreEventBus>,
    updates: Arc<UpdateCoordinator>,
    shutdown: CancellationToken,
    /// Active source resolution for admitted jobs. The map lives in memory
    /// because a probe is a process; the admitted job itself is durable.
    admission_probes: Arc<Mutex<HashMap<JobId, ProbeId>>>,
    started_at: Instant,
}

impl ApiService {
    pub fn new(
        context: Arc<CoreContext>,
        scheduler: mpsc::Sender<SchedulerCommand>,
        probes: Arc<ProbeService>,
        bus: Arc<CoreEventBus>,
        updates: Arc<UpdateCoordinator>,
        shutdown: CancellationToken,
    ) -> Self {
        Self {
            context,
            scheduler,
            probes,
            bus,
            updates,
            shutdown,
            admission_probes: Arc::new(Mutex::new(HashMap::new())),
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
        mapping::library_entry_to_dto(entry, Some(roots))
    }

    async fn jobs_with_progress(&self, jobs: Vec<Job>) -> Vec<JobDto> {
        jobs.iter()
            .map(|job| {
                let progress = self.context.progress.get(job.id);
                mapping::job_to_dto(job, progress.as_ref())
            })
            .collect()
    }

    /// Serializes tasks with their preview and library state.
    ///
    /// The downloads section renders one card per task, so every card needs the
    /// same data: the preview the core downloaded, the library record of a
    /// finished file and the path that open, reveal and drag act on. Sizes,
    /// records and roots are fetched once for the whole batch.
    async fn task_dtos(&self, tasks: &[Task]) -> Vec<TaskDto> {
        if tasks.is_empty() {
            return Vec::new();
        }
        let ids: Vec<TaskId> = tasks.iter().map(|task| task.id).collect();
        let sizes = self
            .context
            .library
            .sizes_for_tasks(&ids)
            .await
            .unwrap_or_default();
        let entries = self
            .context
            .library
            .entries_for_tasks(&ids)
            .await
            .unwrap_or_default();
        let roots = self.root_paths().await;
        let mut by_task: HashMap<TaskId, &LibraryEntry> = HashMap::new();
        for entry in &entries {
            by_task.entry(entry.task_id).or_insert(entry);
        }
        tasks
            .iter()
            .map(|task| {
                let entry = by_task.get(&task.id).copied();
                let mut dto = mapping::task_to_dto(
                    task,
                    sizes.get(&task.id).copied().unwrap_or(0),
                    &self.context.previews.cache().state(task.id),
                    entry.map(|value| value.id),
                );
                if let Some(entry) = entry {
                    dto.primary_path = primary_path(entry, &roots);
                }
                dto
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
                self.context
                    .events
                    .publish(CoreEvent::ShuttingDown { for_update: false });
                let _ = self.scheduler.send(SchedulerCommand::Shutdown).await;
                self.shutdown.cancel();
                Self::empty()
            }
            request::Kind::ProbeRun(payload) => self.probe_run(payload).await,
            request::Kind::ProbeCancel(payload) => {
                if let Ok(id) = payload.probe_id.parse::<ProbeId>() {
                    self.probes.cancel(id).await;
                }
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
                if let Ok(id) = payload.job_id.parse::<JobId>() {
                    self.cancel_admission(id).await;
                }
                self.job_command(payload.job_id, SchedulerCommand::CancelJob)
                    .await
            }
            request::Kind::JobsRetryFailed(payload) => {
                self.jobs_retry_failed(payload.job_id).await
            }
            request::Kind::JobsRemove(payload) => self.jobs_remove(payload.job_id).await,
            request::Kind::TasksList(payload) => self.tasks_list(payload).await,
            request::Kind::TasksRecent(payload) => {
                let tasks = self
                    .context
                    .tasks
                    .recent_tasks(payload.limit.clamp(1, 1000))
                    .await
                    .unwrap_or_default();
                let total = tasks.len() as u64;
                let dtos = self.task_dtos(&tasks).await;
                Self::ok(response::Kind::Tasks(TaskListDto { tasks: dtos, total }))
            }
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
            request::Kind::TasksPause(payload) => match payload.task_id.parse() {
                Ok(id) => {
                    let _ = self.scheduler.send(SchedulerCommand::PauseTask(id)).await;
                    Self::empty()
                }
                Err(_) => Self::error("request.invalid_id", "task id is malformed"),
            },
            request::Kind::TasksResume(payload) => match payload.task_id.parse() {
                Ok(id) => {
                    let _ = self.scheduler.send(SchedulerCommand::ResumeTask(id)).await;
                    Self::empty()
                }
                Err(_) => Self::error("request.invalid_id", "task id is malformed"),
            },
            request::Kind::TasksRemove(payload) => self.tasks_remove(payload.task_id).await,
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
            request::Kind::SettingsPatch(payload) => self.settings_patch(payload).await,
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
            request::Kind::ToolsInstall(_) => self.tools_install().await,
            request::Kind::ToolsActivate(payload) => {
                match services::activate_toolchain(&self.context, &payload.set_id).await {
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
            request::Kind::OutputRootGet(_) => self.output_root_get().await,
            request::Kind::OutputRootSet(payload) => self.output_root_set(payload.path).await,
            request::Kind::QuickDownload(payload) => self.quick_download(payload).await,
            request::Kind::UpdateStatus(_) => self.update_status().await,
            request::Kind::UpdatesRun(_) => self.updates_run().await,
            request::Kind::UpdateReady(_) => self.update_ready().await,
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
        let task_dtos = self.task_dtos(&tasks).await;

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
        let output_root = self.active_output_root().await;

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
            output_root: output_root.as_ref().map(output_root_dto),
            progress,
            options_catalog: Some(mapping::options_catalog_to_dto()),
        }))
    }

    async fn system_info(&self) -> Response {
        let data_dir = self.context.data_dir.clone();
        let database_path = data_dir.join("watermelon.db");
        let database_size = std::fs::metadata(&database_path)
            .map(|metadata| metadata.len())
            .unwrap_or(0);
        let free_disk = free_space(&self.context, &data_dir).unwrap_or(0);
        // One query serves both counters. Two identical reads would double the
        // database work for a status request that arrives on every page load.
        let tasks = self
            .context
            .tasks
            .recent_tasks(2000)
            .await
            .unwrap_or_default();
        let active = tasks
            .iter()
            .filter(|task| {
                matches!(
                    task.state,
                    watermelon_domain::TaskState::Running
                        | watermelon_domain::TaskState::Finalizing
                )
            })
            .count() as u32;
        let pending = tasks
            .iter()
            .filter(|task| task.state == watermelon_domain::TaskState::Pending)
            .count() as u32;
        let toolchain_ready = self.context.active_toolchain().await.is_some();

        Self::ok(response::Kind::SystemInfo(SystemInfoDto {
            core_version: env!("CARGO_PKG_VERSION").to_string(),
            protocol_version: watermelon_ipc::PROTOCOL_VERSION.to_string(),
            os: self.context.os.clone(),
            data_dir: data_dir.to_string_lossy().to_string(),
            database_size_bytes: database_size,
            free_disk_bytes: free_disk,
            active_tasks: active,
            pending_tasks: pending,
            toolchain_ready,
            logs_dir: self
                .context
                .data_dir
                .join("logs")
                .to_string_lossy()
                .to_string(),
        }))
    }

    async fn probe_run(&self, payload: watermelon_ipc::proto::ProbeRunRequest) -> Response {
        let options = match payload.options.as_ref() {
            Some(dto) => match mapping::options_from_dto(dto) {
                Ok(options) => options,
                Err(error) => return Self::error(error.code(), error.to_string()),
            },
            None => DownloadOptions::default(),
        };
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
            if let Ok(Some(job)) = self
                .context
                .store
                .find_job_by_request(&payload.request_id)
                .await
            {
                let progress = self.context.progress.get(job.id);
                return Self::ok(response::Kind::Job(mapping::job_to_dto(
                    &job,
                    progress.as_ref(),
                )));
            }
        }

        let probe_id = match payload.probe_id.parse::<ProbeId>() {
            Ok(id) => id,
            Err(_) => return Self::error("request.invalid_id", "probe id is malformed"),
        };
        let options = match payload.options.as_ref() {
            Some(dto) => match mapping::options_from_dto(dto) {
                Ok(options) => Some(options),
                Err(error) => return Self::error(error.code(), error.to_string()),
            },
            None => None,
        };
        let Some(session) = self.probes.take(probe_id).await else {
            return Self::error("probe.not_found", "probe session expired or does not exist");
        };
        match create_job_from_probe(
            &self.context,
            &self.scheduler,
            &session,
            &payload.profile_id,
            options,
            &payload.title,
            &payload.selection,
            &payload.request_id,
        )
        .await
        {
            Ok(job) => {
                let progress = self.context.progress.get(job.id);
                Self::ok(response::Kind::Job(mapping::job_to_dto(
                    &job,
                    progress.as_ref(),
                )))
            }
            Err((code, message)) => {
                self.probes.restore(session).await;
                Self::error(&code, message)
            }
        }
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

    /// Retries failed work.
    ///
    /// A job that failed during source resolution has no tasks and no manifest.
    /// Sending it to the scheduler would leave an empty queued job behind, so
    /// it returns to probing and resolves its source again under the same job
    /// id. A job with tasks uses the scheduler retry path.
    async fn jobs_retry_failed(&self, job_id: String) -> Response {
        let Ok(id) = job_id.parse::<JobId>() else {
            return Self::error("request.invalid_id", "job id is malformed");
        };
        let job = match self.context.store.get_job(id).await {
            Ok(Some(job)) => job,
            Ok(None) => return Self::error("job.not_found", "job does not exist"),
            Err(error) => return Self::error("store.error", error.to_string()),
        };
        if job.state == JobState::Failed && job.manifest_total == 0 {
            let mut updated = job;
            updated.state = JobState::Probing;
            updated.error = None;
            updated.updated_at = Utc::now();
            if let Err(error) = self.context.store.update_job(&updated).await {
                return Self::error("store.error", error.to_string());
            }
            self.context
                .events
                .publish(CoreEvent::JobChanged(updated.clone()));
            let options = updated.options.clone();
            if let Err((code, message)) = self.start_admission(updated.clone(), options).await {
                fail_admission_with(&self.context, updated.id, &code, &message).await;
            }
            return Self::empty();
        }
        self.job_command(job_id, SchedulerCommand::RetryFailed).await
    }

    /// Removes a job through the scheduler.
    ///
    /// The scheduler owns active runners, so it cancels them, deletes the job
    /// and answers once the row is gone. The client never observes a job that
    /// is deleted while its runner still writes files.
    async fn jobs_remove(&self, job_id: String) -> Response {
        let Ok(id) = job_id.parse::<JobId>() else {
            return Self::error("request.invalid_id", "job id is malformed");
        };
        self.cancel_admission(id).await;
        let (completion, result) = oneshot::channel();
        if self
            .scheduler
            .send(SchedulerCommand::RemoveJob {
                job_id: id,
                completion,
            })
            .await
            .is_err()
        {
            return Self::error("scheduler.unavailable", "the scheduler is not running");
        }
        match result.await {
            Ok(Ok(())) => Self::empty(),
            Ok(Err(error)) => Self::error("store.error", error),
            Err(_) => Self::error("scheduler.unavailable", "the scheduler did not answer"),
        }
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
        let total = self
            .context
            .store
            .count_tasks(job_id, &[])
            .await
            .unwrap_or(0);
        let dtos = self.task_dtos(&tasks).await;
        Self::ok(response::Kind::Tasks(TaskListDto { tasks: dtos, total }))
    }

    async fn task_get(&self, task_id: String) -> Response {
        let Ok(id) = task_id.parse() else {
            return Self::error("request.invalid_id", "task id is malformed");
        };
        match self.context.tasks.get_task(id).await {
            Ok(Some(task)) => match self.task_dtos(std::slice::from_ref(&task)).await.pop() {
                Some(dto) => Self::ok(response::Kind::Task(dto)),
                None => Self::error("task.not_found", "task does not exist"),
            },
            Ok(None) => Self::error("task.not_found", "task does not exist"),
            Err(error) => Self::error("store.error", error.to_string()),
        }
    }

    /// Removes one task through the scheduler.
    ///
    /// The scheduler owns the runner, so it cancels the process and deletes the
    /// row before the answer. A removed task also drops its preview; the
    /// downloaded file and its library record stay.
    async fn tasks_remove(&self, task_id: String) -> Response {
        let Ok(id) = task_id.parse::<TaskId>() else {
            return Self::error("request.invalid_id", "task id is malformed");
        };
        let (completion, result) = oneshot::channel();
        if self
            .scheduler
            .send(SchedulerCommand::RemoveTask {
                task_id: id,
                completion,
            })
            .await
            .is_err()
        {
            return Self::error("scheduler.unavailable", "the scheduler is not running");
        }
        match result.await {
            Ok(Ok(())) => Self::empty(),
            Ok(Err(error)) => Self::error("store.error", error),
            Err(_) => Self::error("scheduler.unavailable", "the scheduler did not answer"),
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
        // Explorer opens the Desktop when a reveal target does not exist, which
        // looks like the wrong folder. A missing file is reported instead, so
        // the card never sends the user to a folder that has no download.
        // The filesystem port applies the extended-length prefix, so a path
        // beyond MAX_PATH is checked correctly instead of being reported as
        // missing by the plain Windows API.
        if !self.context.fs.exists(&path).await {
            return Self::error(
                "library.file_missing",
                "the downloaded file no longer exists",
            );
        }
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

    async fn settings_patch(
        &self,
        payload: watermelon_ipc::proto::SettingsPatchRequest,
    ) -> Response {
        let Some(patch) = payload.patch else {
            return Self::error("request.empty_payload", "settings patch is missing");
        };
        // Serialize the whole read-modify-write pass. Two clients that patch
        // different fields at the same time must not overwrite each other with
        // a stale snapshot, and a proxy secret must not be written for a patch
        // whose value the core then rejects.
        let _guard = self.context.settings_write.lock().await;
        let mut settings = self.context.settings_snapshot().await;
        if let Err(error) = mapping::apply_settings_patch(&mut settings, &patch) {
            return Self::error(error.code(), error.to_string());
        }
        if let Err(error) = settings.validate() {
            return Self::error(error.code(), error.to_string());
        }
        if patch.proxy.is_some()
            || payload.clear_proxy_password
            || !payload.proxy_password.is_empty()
        {
            let password = if payload.clear_proxy_password {
                ProxyPasswordUpdate::Clear
            } else if payload.proxy_password.is_empty() {
                ProxyPasswordUpdate::Unchanged
            } else {
                ProxyPasswordUpdate::Set(payload.proxy_password)
            };
            settings.network.proxy = match self
                .context
                .network
                .apply_proxy(settings.network.proxy.clone(), password)
                .await
            {
                Ok(proxy) => proxy,
                Err(error) => return Self::error("settings.proxy", error),
            };
        }
        if patch.cookies.is_some() {
            settings.network.cookies = match self
                .context
                .network
                .apply_cookies(settings.network.cookies.clone())
                .await
            {
                Ok(cookies) => cookies,
                Err(error) => return Self::error("settings.cookies", error),
            };
        }
        if let Err(error) = settings.validate() {
            return Self::error(error.code(), error.to_string());
        }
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
            match mapping::options_from_dto(options) {
                Ok(value) => profile.options = value,
                Err(error) => return Self::error(error.code(), error.to_string()),
            }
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

    async fn tools_install(&self) -> Response {
        let context = self.context.clone();
        let cancel = self.shutdown.clone();
        let events = context.events.clone();
        let sink_events = events.clone();
        let progress: watermelon_toolchain::ProgressSink =
            Arc::new(move |step| sink_events.publish(services::install_progress_event(step)));
        match services::install_toolchain(&context, progress, cancel).await {
            Ok(outcome) => {
                context.logger.log(
                    LogEntry::new(LogLevel::Info, "toolchain", "toolchain installed")
                        .field("set_id", outcome.record.set_id),
                );
                Self::ok(response::Kind::Tools(self.toolchain_list().await))
            }
            Err(error) => {
                context.logger.log(
                    LogEntry::new(LogLevel::Error, "toolchain", "toolchain install failed")
                        .field("error", error.clone()),
                );
                events.publish(services::toolchain_install_failed_event(&error));
                Self::error("toolchain.install", error)
            }
        }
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
        let selected = active_jar_id(&self.context).await;
        let jars = self.context.network.list().await.unwrap_or_default();
        // The badge follows the stored list: an id that no longer resolves is
        // never reported as active, so the page cannot claim a jar the core is
        // unable to materialize. A row whose encrypted contents are gone is
        // reported as unusable instead of being offered as a choice.
        let mut rows = Vec::with_capacity(jars.len());
        let mut active = None;
        for jar in &jars {
            let usable = self.context.network.usable(jar.id).await;
            let is_active = usable && selected == Some(jar.id);
            if is_active {
                active = Some(jar.id);
            }
            rows.push(mapping::cookie_jar_to_dto(jar, is_active, usable));
        }
        Self::ok(response::Kind::Cookies(CookieJarListDto {
            jars: rows,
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
            .engine_context_for(&engine.descriptor().id, self.shutdown.clone())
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
            Ok(_) => {
                self.publish_settings().await;
                self.cookies_response().await
            }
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
            Ok(_) => {
                self.publish_settings().await;
                self.cookies_response().await
            }
            Err(error) => Self::error("cookies.import_failed", error),
        }
    }

    async fn cookies_delete(&self, jar_id: String) -> Response {
        let Ok(id) = jar_id.parse::<CookieJarId>() else {
            return Self::error("request.invalid_id", "cookie jar id is malformed");
        };
        match self.context.network.delete(id).await {
            Ok(()) => {
                self.publish_settings().await;
                self.cookies_response().await
            }
            Err(error) => Self::error("cookies.delete_failed", error),
        }
    }

    /// Publishes the stored settings so every client sees a change made by a
    /// cookie operation that also updates the selection.
    async fn publish_settings(&self) {
        let settings = self.context.settings_snapshot().await;
        self.context
            .events
            .publish(CoreEvent::SettingsChanged(settings));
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
            "protocol_version": watermelon_ipc::PROTOCOL_VERSION,
            "os": self.context.os,
            "arch": std::env::consts::ARCH,
            "data_dir": self.context.data_dir.to_string_lossy(),
            "uptime_seconds": self.started_at.elapsed().as_secs(),
            "jobs": jobs.len(),
            "library_entries": library.len(),
            "active_toolchain": toolchain,
            "settings": settings,
            "schema_version": watermelon_infrastructure::db::SCHEMA_VERSION,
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

    async fn active_output_root(&self) -> Option<OutputRoot> {
        let settings = self.context.settings_snapshot().await;
        let id = settings.output_root?;
        self.context.output_roots.get(id).await.ok().flatten()
    }

    async fn output_root_get(&self) -> Response {
        match self.active_output_root().await {
            Some(root) => Self::ok(response::Kind::OutputRoot(output_root_dto(&root))),
            None => Self::error("output_root.missing", "no output folder is configured"),
        }
    }

    /// Selects the only output folder.
    ///
    /// The folder record is reused when the same path was used before, so
    /// artifacts of earlier downloads keep their root reference.
    async fn output_root_set(&self, path: String) -> Response {
        let path = std::path::PathBuf::from(path.trim());
        if !path.is_absolute() {
            return Self::error("output_root.invalid", "path must be absolute");
        }
        if let Err(error) = std::fs::create_dir_all(&path) {
            return Self::error("output_root.invalid", error.to_string());
        }
        let canonical = path.canonicalize().unwrap_or_else(|_| path.clone());
        let existing = self.context.output_roots.list().await.unwrap_or_default();
        let root = match existing.into_iter().find(|root| {
            root.path
                .canonicalize()
                .unwrap_or_else(|_| root.path.clone())
                == canonical
        }) {
            Some(root) => root,
            None => {
                let root = OutputRoot {
                    id: OutputRootId::new(),
                    path,
                    created_at: Utc::now(),
                };
                if let Err(error) = self.context.output_roots.upsert(&root).await {
                    return Self::error("store.error", error.to_string());
                }
                root
            }
        };

        let _guard = self.context.settings_write.lock().await;
        let mut settings = self.context.settings_snapshot().await;
        if settings.output_root != Some(root.id) {
            settings.output_root = Some(root.id);
            if let Err(error) = self.context.settings.save(&settings).await {
                return Self::error("store.error", error.to_string());
            }
            let _ = self.context.reload_settings().await;
            self.context
                .events
                .publish(CoreEvent::SettingsChanged(settings));
        }
        Self::ok(response::Kind::OutputRoot(output_root_dto(&root)))
    }

    async fn update_status(&self) -> Response {
        let status = self.updates.status().await;
        Self::ok(response::Kind::UpdateStatus(mapping::update_status_to_dto(
            &status,
        )))
    }

    async fn updates_run(&self) -> Response {
        let status = self.updates.run().await;
        Self::ok(response::Kind::UpdateStatus(mapping::update_status_to_dto(
            &status,
        )))
    }

    /// Removes the restart marker after the new build loaded its data.
    async fn update_ready(&self) -> Response {
        let status = self.updates.mark_ready().await;
        Self::ok(response::Kind::UpdateStatus(mapping::update_status_to_dto(
            &status,
        )))
    }

    /// Starts a download of the whole source with the default options.
    ///
    /// The job is admitted before probing, so the queue shows the item as soon
    /// as the request is accepted. Probing resolves the source in the background
    /// and either installs the manifest into the same job or marks that job
    /// failed with the reason.
    async fn quick_download(&self, payload: QuickDownloadRequest) -> Response {
        let source = JobSource::Url {
            url: payload.url.trim().to_string(),
        };
        if let Err(error) = source.validate() {
            return Self::error(error.code(), error.to_string());
        }
        let request_id = payload.request_id.trim();
        if !request_id.is_empty() {
            if let Ok(Some(existing)) = self.context.store.find_job_by_request(request_id).await {
                self.context
                    .events
                    .publish(CoreEvent::JobChanged(existing.clone()));
                return Self::ok(response::Kind::QuickDownload(QuickDownloadStartedDto {
                    job_id: existing.id.to_string(),
                }));
            }
        }

        let settings = self.context.settings_snapshot().await;
        let options = quick_download_options(&settings);
        if let Err(error) = options.validate() {
            return Self::error(error.code(), error.to_string());
        }
        let profile = match services::default_profile(&self.context).await {
            Ok(profile) => profile,
            Err(error) => return Self::error("profile.error", error),
        };
        if let Err(error) = profile.naming.validate() {
            return Self::error(error.code(), error.to_string());
        }
        let toolchain = self.context.active_toolchain().await;
        let capabilities = toolchain
            .as_ref()
            .map(|state| state.capabilities.clone())
            .unwrap_or_default();
        let Some(engine) = self.context.engines.resolve_for(None, &capabilities) else {
            return Self::error("engine.not_available", "no engine is available");
        };

        let engine_id = engine.descriptor().id.clone();
        let toolchain_set_id = toolchain
            .as_ref()
            .and_then(|state| state.set_id.parse().ok());
        let title = source.display();
        let mut job = Job::new(
            source,
            engine_id,
            toolchain_set_id,
            Some(profile.id),
            settings.output_root,
            title,
            options.clone(),
            profile.naming.clone(),
            0,
            Utc::now(),
        );
        job.state = JobState::Probing;

        let manifest = JobManifest::empty();
        let binding = (!request_id.is_empty()).then_some(request_id);
        if let Err(error) = self
            .context
            .store
            .insert_job_with_request(&job, &manifest, binding)
            .await
        {
            if !request_id.is_empty() {
                if let Ok(Some(existing)) =
                    self.context.store.find_job_by_request(request_id).await
                {
                    self.context
                        .events
                        .publish(CoreEvent::JobChanged(existing.clone()));
                    return Self::ok(response::Kind::QuickDownload(QuickDownloadStartedDto {
                        job_id: existing.id.to_string(),
                    }));
                }
            }
            return Self::error("store.error", error.to_string());
        }

        self.context
            .events
            .publish(CoreEvent::JobChanged(job.clone()));
        if let Err((code, message)) = self.start_admission(job.clone(), options).await {
            fail_admission_with(&self.context, job.id, &code, &message).await;
        }
        Self::ok(response::Kind::QuickDownload(QuickDownloadStartedDto {
            job_id: job.id.to_string(),
        }))
    }

    /// Starts source resolution for an admitted job.
    async fn start_admission(
        &self,
        job: Job,
        options: DownloadOptions,
    ) -> Result<(), (String, String)> {
        let (probe_id, completion) = self
            .probes
            .start_for_job(job.source.clone(), options)
            .await
            .map_err(|error| ("probe.start_failed".to_string(), error))?;
        self.admission_probes.lock().await.insert(job.id, probe_id);
        let context = self.context.clone();
        let scheduler = self.scheduler.clone();
        let admission_probes = self.admission_probes.clone();
        let job_id = job.id;
        tokio::spawn(async move {
            let outcome = completion.await;
            match outcome {
                Ok(Ok(session)) => {
                    let profile = match services::default_profile(&context).await {
                        Ok(profile) => profile,
                        Err(error) => {
                            if admission_probes.lock().await.get(&job_id) == Some(&probe_id) {
                                fail_admission_with(&context, job_id, "profile.error", &error)
                                    .await;
                            }
                            let mut probes = admission_probes.lock().await;
                            if probes.get(&job_id) == Some(&probe_id) {
                                probes.remove(&job_id);
                            }
                            return;
                        }
                    };
                    let now = Utc::now();
                    let draft = build_job(BuildJobParams {
                        source: session.source.clone(),
                        engine_id: session.engine_id.clone(),
                        toolchain_set_id: session
                            .toolchain_set_id
                            .as_deref()
                            .and_then(|value| value.parse().ok()),
                        profile: &profile,
                        options: job.options.clone(),
                        output_root_id: job.output_root_id,
                        title: session.title.clone(),
                        probe_manifest: &session.manifest,
                        selection: &[],
                        now,
                    });
                    match draft {
                        Ok(draft) => {
                            let mut updated = job.clone();
                            updated.engine_id = session.engine_id.clone();
                            updated.toolchain_set_id = session
                                .toolchain_set_id
                                .as_deref()
                                .and_then(|value| value.parse().ok());
                            updated.title = draft.job.title.clone();
                            updated.state = JobState::Queued;
                            updated.manifest_total = draft.manifest.total;
                            updated.updated_at = now;
                            updated.error = None;
                            match context.store.complete_probe(&updated, &draft.manifest).await {
                                Ok(true) => {
                                    context
                                        .progress
                                        .set_job_total(updated.id, updated.manifest_total);
                                    context.events.publish(CoreEvent::JobChanged(updated));
                                    let _ = scheduler.send(SchedulerCommand::Wake).await;
                                }
                                Ok(false) => {}
                                Err(error) => {
                                    if admission_probes.lock().await.get(&job_id) == Some(&probe_id)
                                    {
                                        fail_admission_with(
                                            &context,
                                            job_id,
                                            "store.error",
                                            &error.to_string(),
                                        )
                                        .await;
                                    }
                                }
                            }
                        }
                        Err(error) => {
                            if admission_probes.lock().await.get(&job_id) == Some(&probe_id) {
                                fail_admission_with(
                                    &context,
                                    job_id,
                                    error.code(),
                                    &error.to_string(),
                                )
                                .await;
                            }
                        }
                    }
                }
                Ok(Err(warning)) => {
                    if admission_probes.lock().await.get(&job_id) == Some(&probe_id) {
                        fail_admission_with(&context, job_id, &warning.code, &warning.message)
                            .await;
                    }
                }
                Err(_) => {}
            }
            let mut probes = admission_probes.lock().await;
            if probes.get(&job_id) == Some(&probe_id) {
                probes.remove(&job_id);
            }
        });
        Ok(())
    }

    /// Cancels source resolution for a job the user removed or cancelled.
    async fn cancel_admission(&self, job_id: JobId) {
        if let Some(probe_id) = self.admission_probes.lock().await.remove(&job_id) {
            self.probes.cancel(probe_id).await;
        }
    }

    /// Restarts source resolution for admitted jobs left probing by a restart.
    pub async fn resume_probing_jobs(&self) {
        let jobs = self.context.store.probing_jobs().await.unwrap_or_default();
        for job in jobs {
            if self.admission_probes.lock().await.contains_key(&job.id) {
                continue;
            }
            let options = job.options.clone();
            if let Err((code, message)) = self.start_admission(job.clone(), options).await {
                fail_admission_with(&self.context, job.id, &code, &message).await;
            }
        }
    }
}

/// Marks an admitted job failed while it is still resolving its source.
async fn fail_admission_with(
    context: &Arc<CoreContext>,
    job_id: JobId,
    code: &str,
    message: &str,
) {
    let Ok(Some(mut job)) = context.store.get_job(job_id).await else {
        return;
    };
    if job.state != JobState::Probing {
        return;
    }
    job.state = JobState::Failed;
    job.error = Some(ErrorInfo {
        code: code.to_string(),
        message: message.to_string(),
    });
    job.updated_at = Utc::now();
    if matches!(context.store.fail_probe(&job).await, Ok(true)) {
        context.events.publish(CoreEvent::JobChanged(job));
    }
}

/// Absolute path of the primary artifact of a library entry.
fn primary_path(entry: &LibraryEntry, roots: &HashMap<OutputRootId, std::path::PathBuf>) -> String {
    let Some(primary) = entry.primary_artifact() else {
        return String::new();
    };
    roots
        .get(&primary.root_id)
        .map(|root| {
            root.join(primary.relative_path.to_path_buf())
                .to_string_lossy()
                .to_string()
        })
        .unwrap_or_default()
}

/// Wire form of the configured output root.
fn output_root_dto(root: &OutputRoot) -> OutputRootDto {
    OutputRootDto {
        id: root.id.to_string(),
        path: root.path.to_string_lossy().to_string(),
    }
}

/// Download options for a quick download.
///
/// A quick download has no options card, so the stored defaults decide the
/// quality and whether paid promotion is removed. The height is a ceiling: the
/// job takes the best stream at or below it and falls back to the best available
/// one only when the source offers nothing lower. The list of accepted heights
/// is published through the options catalog, which keeps the client free of a
/// hardcoded preset table.
fn quick_download_options(settings: &AppSettings) -> DownloadOptions {
    let mut options = DownloadOptions::default();
    if settings.quick_download.audio_only {
        options.quality = Quality::Audio;
        options.audio_format = settings.quick_download.audio_format;
    } else if settings.quick_download.height_cap {
        options.quality = Quality::Height(settings.quick_download.height);
    }
    if settings.quick_download.remove_ads {
        options.sponsorblock = SponsorBlockMode::Remove;
    }
    options
}

/// Creates and queues a job from a finished probe session.
///
/// Both the explicit add flow and quick download use this function, so option,
/// naming and output folder resolution live in one place. The caller passes
/// typed options, so a wire format never travels through the job factory.
async fn create_job_from_probe(
    context: &Arc<CoreContext>,
    scheduler: &mpsc::Sender<SchedulerCommand>,
    session: &ProbeSession,
    profile_id: &str,
    options: Option<DownloadOptions>,
    title: &str,
    selection: &[u32],
    request_id: &str,
) -> Result<Job, (String, String)> {
    let profile: Profile = if profile_id.is_empty() {
        services::default_profile(context)
            .await
            .map_err(|error| ("store.error".to_string(), error))?
    } else {
        let id = profile_id.parse::<ProfileId>().map_err(|_| {
            (
                "request.invalid_id".to_string(),
                "profile id is malformed".to_string(),
            )
        })?;
        match context.profiles.get(id).await {
            Ok(Some(profile)) => profile,
            Ok(None) => {
                return Err((
                    "profile.not_found".to_string(),
                    "profile does not exist".to_string(),
                ))
            }
            Err(error) => return Err(("store.error".to_string(), error.to_string())),
        }
    };

    let options = options.unwrap_or_else(|| profile.options.clone());
    let title = if title.trim().is_empty() {
        session.title.clone()
    } else {
        title.to_string()
    };
    let output_root_id = context.settings_snapshot().await.output_root;

    let draft = build_job(BuildJobParams {
        source: session.source.clone(),
        engine_id: session.engine_id.clone(),
        toolchain_set_id: session
            .toolchain_set_id
            .as_deref()
            .and_then(|set_id| set_id.parse().ok()),
        profile: &profile,
        options,
        output_root_id,
        title,
        probe_manifest: &session.manifest,
        selection,
        now: Utc::now(),
    })
    .map_err(|error| (error.code().to_string(), error.to_string()))?;

    let mut job = draft.job;
    job.state = JobState::Queued;

    context
        .store
        .insert_job_with_request(&job, &draft.manifest, Some(request_id))
        .await
        .map_err(|error| ("store.error".to_string(), error.to_string()))?;
    context.progress.set_job_total(job.id, draft.manifest.total);
    context.events.publish(CoreEvent::JobChanged(job.clone()));
    let _ = scheduler.send(SchedulerCommand::Wake).await;
    Ok(job)
}

/// Free space on the volume that contains the given directory.
fn free_space(context: &CoreContext, path: &std::path::Path) -> Option<u64> {
    context.shell.free_space(path)
}
