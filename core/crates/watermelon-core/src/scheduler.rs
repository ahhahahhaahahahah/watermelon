//! Scheduler.
//!
//! One task owns the queue. It materializes tasks from manifests in a bounded
//! window, respects global and per-host limits, starts engines, finalizes files
//! and applies retry policy. Task pickup is atomic because the pending query and
//! the state update happen under the same database lock.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use watermelon_application::{FinalizeRequest, Finalizer};
use watermelon_domain::{
    EngineErrorInfo, EngineErrorKind, ErrorInfo, JobState, Task, TaskId, TaskProgress, TaskState,
    TransferPhase,
};
use watermelon_engine_api::{DownloadRequest, Engine, EngineEvent, EventSink, SharedSink};
use watermelon_ports::{CoreEvent, CoreWarning, LogEntry, LogLevel, TaskStore};

use crate::context::{CoreContext, EngineContextError, ToolchainState};
use crate::progress::ProgressCache;
use crate::services;

const TICK_INTERVAL: Duration = Duration::from_millis(400);
const PROGRESS_INTERVAL: Duration = Duration::from_millis(250);
const MAX_ATTEMPTS: u32 = 4;
const SHUTDOWN_GRACE: Duration = Duration::from_secs(30);

/// Reason recorded on an active task before its cancellation token fires.
const STOP_NONE: u8 = 0;
const STOP_PAUSE: u8 = 1;
const STOP_CANCEL: u8 = 2;
const STOP_SHUTDOWN: u8 = 3;

/// Returned when a task cannot start because its engine needs a toolchain and
/// the job has none. The task stays pending, so it starts as soon as a set is
/// installed.
const TOOLCHAIN_NOT_READY: &str = "toolchain.not_ready";

#[derive(Debug)]
pub enum SchedulerCommand {
    Wake,
    PauseJob(watermelon_domain::JobId),
    ResumeJob(watermelon_domain::JobId),
    CancelJob(watermelon_domain::JobId),
    CancelTask(TaskId),
    RetryTask(TaskId),
    RetryFailed(watermelon_domain::JobId),
    TaskFinished(TaskFinished),
    Shutdown,
}

#[derive(Debug)]
pub struct TaskFinished {
    pub task_id: TaskId,
    pub job_id: watermelon_domain::JobId,
    pub host: String,
    pub outcome: TaskOutcome,
}

#[derive(Debug)]
pub enum TaskOutcome {
    Completed {
        downloaded: u64,
        total: u64,
    },
    Failed {
        error: EngineErrorInfo,
        transient: bool,
    },
    Canceled,
}

pub struct Scheduler {
    context: Arc<CoreContext>,
    command_tx: mpsc::Sender<SchedulerCommand>,
    command_rx: Option<mpsc::Receiver<SchedulerCommand>>,
    active: HashMap<TaskId, ActiveTask>,
    retry_at: HashMap<TaskId, Instant>,
    cancel: CancellationToken,
}

struct ActiveTask {
    cancel: CancellationToken,
    host: String,
    stop_reason: Arc<AtomicU8>,
    handle: Option<JoinHandle<()>>,
}

impl Scheduler {
    pub fn new(context: Arc<CoreContext>, cancel: CancellationToken) -> Self {
        let (command_tx, command_rx) = mpsc::channel(1024);
        Self {
            context,
            command_tx,
            command_rx: Some(command_rx),
            active: HashMap::new(),
            retry_at: HashMap::new(),
            cancel,
        }
    }

    pub fn sender(&self) -> mpsc::Sender<SchedulerCommand> {
        self.command_tx.clone()
    }

    /// Runs until shutdown or cancellation.
    pub async fn run(mut self) {
        let mut rx = match self.command_rx.take() {
            Some(rx) => rx,
            None => return,
        };
        let mut ticker = tokio::time::interval(TICK_INTERVAL);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

        loop {
            tokio::select! {
                _ = self.cancel.cancelled() => {
                    self.shutdown_active().await;
                    break;
                }
                command = rx.recv() => {
                    match command {
                        Some(SchedulerCommand::Shutdown) | None => {
                            self.shutdown_active().await;
                            break;
                        }
                        Some(command) => self.handle(command).await,
                    }
                }
                _ = ticker.tick() => {
                    self.tick().await;
                }
            }
        }
    }

    async fn handle(&mut self, command: SchedulerCommand) {
        match command {
            SchedulerCommand::Wake => {}
            SchedulerCommand::PauseJob(job_id) => self.pause_job(job_id).await,
            SchedulerCommand::ResumeJob(job_id) => self.resume_job(job_id).await,
            SchedulerCommand::CancelJob(job_id) => self.cancel_job(job_id).await,
            SchedulerCommand::CancelTask(task_id) => self.cancel_task(task_id).await,
            SchedulerCommand::RetryTask(task_id) => self.retry_task(task_id).await,
            SchedulerCommand::RetryFailed(job_id) => self.retry_failed(job_id).await,
            SchedulerCommand::TaskFinished(finished) => self.task_finished(finished).await,
            SchedulerCommand::Shutdown => {}
        }
    }

    async fn tick(&mut self) {
        if let Err(error) = self.materialize().await {
            self.context.logger.log(
                LogEntry::new(LogLevel::Error, "scheduler", "materialization failed")
                    .field("error", error),
            );
        }
        self.fill().await;
    }

    /// Creates tasks from manifests in bounded windows.
    async fn materialize(&mut self) -> Result<(), String> {
        let settings = self.context.settings_snapshot().await;
        let window = settings.materialize_window.max(10);
        let cursors = self
            .context
            .store
            .jobs_for_materialization()
            .await
            .map_err(|error| error.to_string())?;

        for cursor in cursors {
            let Some(job) = self
                .context
                .store
                .get_job(cursor.job_id)
                .await
                .map_err(|error| error.to_string())?
            else {
                continue;
            };
            let Some(manifest) = self
                .context
                .store
                .load_manifest(cursor.job_id)
                .await
                .map_err(|error| error.to_string())?
            else {
                continue;
            };

            let start = cursor.materialized as usize;
            if start >= manifest.items.len() {
                continue;
            }
            let end = (start + window as usize).min(manifest.items.len());
            let now = Utc::now();

            let mut tasks = Vec::with_capacity(end - start);
            for (offset, item) in manifest.items[start..end].iter().enumerate() {
                let host = host_of(
                    &item.url,
                    item.playlist_url.as_deref(),
                    &job.source.display(),
                );
                tasks.push(Task {
                    id: TaskId::new(),
                    job_id: job.id,
                    index: cursor.materialized + offset as u32,
                    source_id: item.source_id.clone(),
                    url: item.url.clone(),
                    playlist_url: item.playlist_url.clone(),
                    playlist_index: item.playlist_index,
                    title: item.title.clone(),
                    uploader: item.uploader.clone(),
                    host,
                    state: TaskState::Pending,
                    attempts: 0,
                    error: None,
                    created_at: now,
                    updated_at: now,
                    started_at: None,
                    finished_at: None,
                });
            }

            if tasks.is_empty() {
                continue;
            }

            self.context
                .tasks
                .insert_tasks(&tasks)
                .await
                .map_err(|error| error.to_string())?;

            let materialized = cursor.materialized + tasks.len() as u32;
            self.context
                .store
                .set_manifest_progress(job.id, materialized)
                .await
                .map_err(|error| error.to_string())?;

            self.context.progress.set_job_total(job.id, cursor.total);

            if job.state == JobState::Ready {
                if let Ok(next) = job.state.transition(JobState::Queued) {
                    let mut updated = job.clone();
                    updated.state = next;
                    updated.updated_at = now;
                    let _ = self.context.store.update_job(&updated).await;
                    self.context.events.publish(CoreEvent::JobChanged(updated));
                }
            }
        }

        Ok(())
    }

    /// Starts pending tasks while limits allow.
    async fn fill(&mut self) {
        let settings = self.context.settings_snapshot().await;
        let limit = settings.max_concurrent_tasks as usize;
        if self.active.len() >= limit {
            return;
        }

        let now = Instant::now();
        let fetch = ((limit - self.active.len()) * 3).max(6) as u32;
        let pending = match self.context.tasks.next_pending(fetch).await {
            Ok(tasks) => tasks,
            Err(error) => {
                self.context.logger.log(
                    LogEntry::new(LogLevel::Error, "scheduler", "pending query failed")
                        .field("error", error.to_string()),
                );
                return;
            }
        };

        for task in pending {
            if self.active.len() >= limit {
                break;
            }
            if let Some(at) = self.retry_at.get(&task.id) {
                if *at > now {
                    continue;
                }
                self.retry_at.remove(&task.id);
            }
            let host_active = self
                .active
                .values()
                .filter(|active| active.host == task.host)
                .count();
            if host_active >= settings.max_per_host as usize {
                continue;
            }
            if let Err(error) = self.start_task(task).await {
                if error != TOOLCHAIN_NOT_READY {
                    self.context.logger.log(
                        LogEntry::new(LogLevel::Error, "scheduler", "task start failed")
                            .field("error", error),
                    );
                }
            }
        }
    }

    async fn start_task(&mut self, task: Task) -> Result<(), String> {
        let Some(job) = self
            .context
            .store
            .get_job(task.job_id)
            .await
            .map_err(|error| error.to_string())?
        else {
            return Err("job disappeared".to_string());
        };

        let toolchain = match &job.toolchain_set_id {
            Some(set_id) => {
                match services::toolchain_state_for(&self.context, &set_id.to_string()).await {
                    Ok(state) => Some(state),
                    Err(error) => {
                        let mut failed = task.clone();
                        if failed.state.can_transition_to(TaskState::Failed) {
                            failed.state = TaskState::Failed;
                        }
                        failed.error = Some(ErrorInfo {
                            code: "toolchain.unavailable".to_string(),
                            message: error,
                        });
                        failed.updated_at = Utc::now();
                        failed.finished_at = Some(Utc::now());
                        let _ = self.context.tasks.update_task(&failed).await;
                        self.context.events.publish(CoreEvent::TaskChanged(failed));
                        self.settle_job(task.job_id).await;
                        return Ok(());
                    }
                }
            }
            None => self.context.active_toolchain().await,
        };
        let capabilities = toolchain
            .as_ref()
            .map(|state| state.capabilities.clone())
            .unwrap_or_default();

        let engine = self
            .context
            .engines
            .get(&job.engine_id)
            .ok_or_else(|| format!("engine {} is not registered", job.engine_id))?;
        if toolchain.is_none() && !engine.descriptor().required_capabilities.is_empty() {
            return Err(TOOLCHAIN_NOT_READY.to_string());
        }

        let engine = self
            .context
            .engines
            .resolve_for(Some(&job.engine_id), &capabilities)
            .ok_or_else(|| format!("engine {} is not registered", job.engine_id))?;

        let mut running = task.clone();
        running.state = running
            .state
            .transition(TaskState::Running)
            .map_err(|error| error.to_string())?;
        running.started_at = Some(Utc::now());
        running.updated_at = Utc::now();
        self.context
            .tasks
            .update_task(&running)
            .await
            .map_err(|error| error.to_string())?;

        if job.state == JobState::Queued {
            if let Ok(next) = job.state.transition(JobState::Running) {
                let mut updated = job.clone();
                updated.state = next;
                updated.updated_at = Utc::now();
                let _ = self.context.store.update_job(&updated).await;
                self.context.events.publish(CoreEvent::JobChanged(updated));
            }
        }

        self.context
            .events
            .publish(CoreEvent::TaskChanged(running.clone()));

        let cancel = CancellationToken::new();
        let stop_reason = Arc::new(AtomicU8::new(STOP_NONE));
        let context = self.context.clone();
        let command_tx = self.command_tx.clone();
        let host = task.host.clone();
        let job_id = task.job_id;
        let task_id = task.id;
        let (output_root, root_id) = self.resolve_output_root(&job).await?;
        let runner_reason = stop_reason.clone();
        let runner_cancel = cancel.clone();

        let handle = tokio::spawn(async move {
            let inner = tokio::spawn(run_task(TaskRun {
                context: context.clone(),
                engine,
                toolchain,
                task: running,
                output_root,
                root_id,
                cancel: runner_cancel,
                stop_reason: runner_reason,
            }));
            let outcome = match inner.await {
                Ok(outcome) => outcome,
                Err(error) => {
                    context.logger.log(
                        LogEntry::new(LogLevel::Error, "scheduler", "task runner failed")
                            .field("task_id", task_id.to_string())
                            .field("error", error.to_string()),
                    );
                    TaskOutcome::Failed {
                        error: EngineErrorInfo {
                            kind: EngineErrorKind::Unknown,
                            message: error.to_string(),
                            detail: None,
                            exit_code: None,
                        },
                        transient: false,
                    }
                }
            };
            let _ = command_tx
                .send(SchedulerCommand::TaskFinished(TaskFinished {
                    task_id,
                    job_id,
                    host,
                    outcome,
                }))
                .await;
        });

        self.active.insert(
            task.id,
            ActiveTask {
                cancel,
                host: task.host.clone(),
                stop_reason,
                handle: Some(handle),
            },
        );

        Ok(())
    }

    async fn resolve_output_root(
        &self,
        job: &watermelon_domain::Job,
    ) -> Result<(PathBuf, watermelon_domain::OutputRootId), String> {
        if let Some(root_id) = job.output_root_id {
            if let Some(root) = self
                .context
                .output_roots
                .get(root_id)
                .await
                .map_err(|error| error.to_string())?
            {
                return Ok((root.path, root.id));
            }
        }
        let settings = self.context.settings_snapshot().await;
        if let Some(root_id) = settings.default_output_root {
            if let Some(root) = self
                .context
                .output_roots
                .get(root_id)
                .await
                .map_err(|error| error.to_string())?
            {
                return Ok((root.path, root.id));
            }
        }
        if let Some(root) = self
            .context
            .output_roots
            .list()
            .await
            .map_err(|error| error.to_string())?
            .into_iter()
            .next()
        {
            return Ok((root.path, root.id));
        }
        Err("no output root is configured".to_string())
    }

    async fn task_finished(&mut self, finished: TaskFinished) {
        self.active.remove(&finished.task_id);

        match &finished.outcome {
            TaskOutcome::Completed { downloaded, total } => {
                self.context
                    .progress
                    .task_finished(finished.job_id, false, *downloaded, *total);
            }
            TaskOutcome::Failed { error, transient } => {
                self.context
                    .progress
                    .task_finished(finished.job_id, true, 0, 0);
                if *transient {
                    if let Some(task) = self
                        .context
                        .tasks
                        .get_task(finished.task_id)
                        .await
                        .ok()
                        .flatten()
                    {
                        if task.attempts < MAX_ATTEMPTS {
                            let backoff = Duration::from_secs(2u64.pow(task.attempts.min(5)));
                            self.retry_at
                                .insert(finished.task_id, Instant::now() + backoff);
                        }
                    }
                }
                self.context.logger.log(
                    LogEntry::new(LogLevel::Warn, "scheduler", "task failed")
                        .field("task_id", finished.task_id.to_string())
                        .field("kind", error.kind.as_str())
                        .field("message", error.message.clone()),
                );
            }
            TaskOutcome::Canceled => {}
        }

        if let Some(progress) = self.context.progress.get(finished.job_id) {
            self.context
                .events
                .publish(CoreEvent::JobProgress(progress));
        }

        let _ = finished.host;
        self.settle_job(finished.job_id).await;
    }

    /// Marks a job terminal when no work remains.
    async fn settle_job(&mut self, job_id: watermelon_domain::JobId) {
        let Some(job) = self.context.store.get_job(job_id).await.ok().flatten() else {
            return;
        };
        if job.state.is_terminal() {
            return;
        }

        let remaining = self
            .context
            .tasks
            .count_in_states(
                job_id,
                &[
                    TaskState::Pending,
                    TaskState::Running,
                    TaskState::Finalizing,
                    TaskState::Paused,
                    TaskState::Canceling,
                    TaskState::Interrupted,
                ],
            )
            .await
            .unwrap_or(0);

        let materialized = job.materialized_count as u64;
        if remaining > 0 || materialized < job.manifest_total {
            return;
        }
        let failed = self
            .context
            .tasks
            .count_in_states(job_id, &[TaskState::Failed])
            .await
            .unwrap_or(0);
        let canceled = self
            .context
            .tasks
            .count_in_states(job_id, &[TaskState::Canceled])
            .await
            .unwrap_or(0);
        let completed = self
            .context
            .tasks
            .count_in_states(job_id, &[TaskState::Completed, TaskState::Skipped])
            .await
            .unwrap_or(0);

        let next = if completed == 0 && failed > 0 && canceled == 0 {
            JobState::Failed
        } else if failed > 0 {
            JobState::CompletedWithErrors
        } else if canceled > 0 && completed == 0 {
            JobState::Canceled
        } else {
            JobState::Completed
        };

        if job.state.can_transition_to(next) {
            let mut updated = job.clone();
            updated.state = next;
            updated.updated_at = Utc::now();
            if next == JobState::Failed {
                updated.error = Some(ErrorInfo {
                    code: "job.failed".to_string(),
                    message: "all tasks failed".to_string(),
                });
            }
            let _ = self.context.store.update_job(&updated).await;
            self.context.logger.log(
                LogEntry::new(LogLevel::Info, "scheduler", "job settled")
                    .field("job_id", job_id.to_string())
                    .field("state", next.as_str()),
            );
            self.context.events.publish(CoreEvent::JobChanged(updated));
        } else {
            self.context.logger.log(
                LogEntry::new(
                    LogLevel::Warn,
                    "scheduler",
                    "job settle transition rejected",
                )
                .field("job_id", job_id.to_string())
                .field("from", job.state.as_str())
                .field("to", next.as_str()),
            );
        }
    }

    async fn pause_job(&mut self, job_id: watermelon_domain::JobId) {
        let Ok(tasks) = self
            .context
            .tasks
            .tasks_in_states(job_id, &[TaskState::Pending, TaskState::Running])
            .await
        else {
            return;
        };

        for task in tasks {
            if let Some(active) = self.active.get(&task.id) {
                active.stop_reason.store(STOP_PAUSE, Ordering::SeqCst);
                active.cancel.cancel();
                continue;
            }
            let mut updated = task.clone();
            if updated.state.can_transition_to(TaskState::Paused) {
                updated.state = TaskState::Paused;
                updated.updated_at = Utc::now();
                let _ = self.context.tasks.update_task(&updated).await;
                self.context.events.publish(CoreEvent::TaskChanged(updated));
            }
        }

        self.set_job_state(job_id, JobState::Paused).await;
    }

    async fn resume_job(&mut self, job_id: watermelon_domain::JobId) {
        let Ok(tasks) = self
            .context
            .tasks
            .tasks_in_states(
                job_id,
                &[TaskState::Paused, TaskState::Interrupted, TaskState::Failed],
            )
            .await
        else {
            return;
        };

        for task in tasks {
            let mut updated = task.clone();
            let target = TaskState::Pending;
            if updated.state.can_transition_to(target) {
                updated.state = target;
                updated.updated_at = Utc::now();
                let _ = self.context.tasks.update_task(&updated).await;
                self.context.events.publish(CoreEvent::TaskChanged(updated));
            }
        }

        self.set_job_state(job_id, JobState::Queued).await;
    }

    async fn cancel_job(&mut self, job_id: watermelon_domain::JobId) {
        let Ok(tasks) = self
            .context
            .tasks
            .tasks_in_states(
                job_id,
                &[
                    TaskState::Pending,
                    TaskState::Running,
                    TaskState::Paused,
                    TaskState::Interrupted,
                    TaskState::Failed,
                ],
            )
            .await
        else {
            return;
        };

        for task in tasks {
            if let Some(active) = self.active.get(&task.id) {
                active.stop_reason.store(STOP_CANCEL, Ordering::SeqCst);
                active.cancel.cancel();
                continue;
            }
            let mut updated = task.clone();
            if updated.state.can_transition_to(TaskState::Canceled) {
                updated.state = TaskState::Canceled;
                updated.updated_at = Utc::now();
                let _ = self.context.tasks.update_task(&updated).await;
                self.context.events.publish(CoreEvent::TaskChanged(updated));
            }
        }

        self.set_job_state(job_id, JobState::Canceled).await;
        self.context.progress.clear_job(job_id);
    }

    async fn cancel_task(&mut self, task_id: TaskId) {
        if let Some(active) = self.active.get(&task_id) {
            active.stop_reason.store(STOP_CANCEL, Ordering::SeqCst);
            active.cancel.cancel();
            return;
        }
        if let Ok(Some(task)) = self.context.tasks.get_task(task_id).await {
            if task.state.can_transition_to(TaskState::Canceled) {
                let mut updated = task.clone();
                updated.state = TaskState::Canceled;
                updated.updated_at = Utc::now();
                let _ = self.context.tasks.update_task(&updated).await;
                self.context.events.publish(CoreEvent::TaskChanged(updated));
                self.settle_job(task.job_id).await;
            }
        }
    }

    async fn retry_task(&mut self, task_id: TaskId) {
        if let Ok(Some(task)) = self.context.tasks.get_task(task_id).await {
            if task.state.can_transition_to(TaskState::Pending) {
                let mut updated = task.clone();
                updated.state = TaskState::Pending;
                updated.attempts = 0;
                updated.error = None;
                updated.updated_at = Utc::now();
                let _ = self.context.tasks.update_task(&updated).await;
                self.context.events.publish(CoreEvent::TaskChanged(updated));
                self.set_job_state(task.job_id, JobState::Queued).await;
            }
        }
    }

    async fn retry_failed(&mut self, job_id: watermelon_domain::JobId) {
        let Ok(tasks) = self
            .context
            .tasks
            .tasks_in_states(job_id, &[TaskState::Failed])
            .await
        else {
            return;
        };
        for task in tasks {
            let mut updated = task.clone();
            if updated.state.can_transition_to(TaskState::Pending) {
                updated.state = TaskState::Pending;
                updated.attempts = 0;
                updated.error = None;
                updated.updated_at = Utc::now();
                let _ = self.context.tasks.update_task(&updated).await;
                self.context.events.publish(CoreEvent::TaskChanged(updated));
            }
        }
        self.set_job_state(job_id, JobState::Queued).await;
    }

    async fn set_job_state(&mut self, job_id: watermelon_domain::JobId, target: JobState) {
        let Ok(Some(job)) = self.context.store.get_job(job_id).await else {
            return;
        };
        if job.state == target || !job.state.can_transition_to(target) {
            return;
        }
        let mut updated = job.clone();
        updated.state = target;
        updated.updated_at = Utc::now();
        if target != JobState::Failed {
            updated.error = None;
        }
        let _ = self.context.store.update_job(&updated).await;
        self.context.events.publish(CoreEvent::JobChanged(updated));
    }

    async fn shutdown_active(&mut self) {
        let mut handles: Vec<JoinHandle<()>> = Vec::new();
        for (_, mut active) in self.active.drain() {
            active.stop_reason.store(STOP_SHUTDOWN, Ordering::SeqCst);
            active.cancel.cancel();
            if let Some(handle) = active.handle.take() {
                handles.push(handle);
            }
        }
        if handles.is_empty() {
            return;
        }
        let _ = tokio::time::timeout(SHUTDOWN_GRACE, async {
            for handle in handles {
                let _ = handle.await;
            }
        })
        .await;
    }
}

/// Everything a task runner needs for one attempt.
struct TaskRun {
    context: Arc<CoreContext>,
    engine: Arc<dyn Engine>,
    toolchain: Option<ToolchainState>,
    task: Task,
    output_root: PathBuf,
    root_id: watermelon_domain::OutputRootId,
    cancel: CancellationToken,
    stop_reason: Arc<AtomicU8>,
}

/// Runs one task: engine download, then finalization.
async fn run_task(run: TaskRun) -> TaskOutcome {
    let TaskRun {
        context,
        engine,
        toolchain,
        task,
        output_root,
        root_id,
        cancel,
        stop_reason,
    } = run;
    let Some(job) = context.store.get_job(task.job_id).await.ok().flatten() else {
        return TaskOutcome::Failed {
            error: EngineErrorInfo {
                kind: EngineErrorKind::Unknown,
                message: "job disappeared".to_string(),
                detail: None,
                exit_code: None,
            },
            transient: false,
        };
    };

    let staging = output_root
        .join(".watermelon")
        .join("staging")
        .join(job.id.to_string())
        .join(task.id.to_string());

    if let Err(error) = context.fs.create_dir_all(&staging).await {
        return TaskOutcome::Failed {
            error: EngineErrorInfo {
                kind: EngineErrorKind::PathInvalid,
                message: error.to_string(),
                detail: None,
                exit_code: None,
            },
            transient: false,
        };
    }

    let engine_context = match context
        .engine_context_with_network_for(
            &engine.descriptor().id,
            toolchain.as_ref(),
            cancel.clone(),
        )
        .await
    {
        Ok(engine_context) => engine_context,
        Err(error) => {
            let kind = match &error {
                EngineContextError::MissingToolchain => EngineErrorKind::ProcessMissing,
                EngineContextError::Network(_) => EngineErrorKind::Network,
            };
            return TaskOutcome::Failed {
                error: EngineErrorInfo {
                    kind,
                    message: error.to_string(),
                    detail: None,
                    exit_code: None,
                },
                transient: false,
            };
        }
    };

    let sink_downloaded = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let sink_total = Arc::new(std::sync::atomic::AtomicU64::new(0));

    let sink: SharedSink = Arc::new(TaskSink {
        context: context.clone(),
        task_id: task.id,
        job_id: task.job_id,
        item_index: task.index,
        item_count: job.manifest_total.min(u32::MAX as u64) as u32,
        last_emit: std::sync::Mutex::new(None),
        downloaded: sink_downloaded.clone(),
        total: sink_total.clone(),
    });

    let request = DownloadRequest {
        task_id: task.id,
        job_id: task.job_id,
        url: task.url.clone(),
        playlist_url: task.playlist_url.clone(),
        playlist_index: task.playlist_index,
        item_index: task.index,
        item_count: sink_item_count(&job),
        title: task.title.clone(),
        options: job.options.clone(),
        staging_dir: staging.clone(),
        output_root: output_root.clone(),
    };

    let cookie_session = engine_context.cookies.clone();
    let download_result = engine.download(request, engine_context, sink.clone()).await;

    // A download rotates the site session cookies. Persist the file before the
    // materialized copy is dropped, otherwise the stored jar goes stale after
    // the first request and the next one fails with an authentication wall.
    if let Some(cookies) = &cookie_session {
        if let Err(error) = context.network.persist_materialized(cookies).await {
            context.logger.log(
                LogEntry::new(LogLevel::Warn, "network", "cookie jar refresh failed")
                    .field("task_id", task.id.to_string())
                    .field("error", error),
            );
        }
    }

    context.logger.log(
        LogEntry::new(LogLevel::Debug, "scheduler", "engine finished")
            .field("task_id", task.id.to_string())
            .field(
                "result",
                match &download_result {
                    Ok(_) => "ok".to_string(),
                    Err(error) => error.kind().as_str().to_string(),
                },
            ),
    );

    if let Err(error) = &download_result {
        if error.kind() == EngineErrorKind::Canceled || cancel.is_cancelled() {
            let reason = stop_reason.load(Ordering::SeqCst);
            let mut updated = task.clone();
            let target = match reason {
                STOP_PAUSE => TaskState::Paused,
                STOP_SHUTDOWN => TaskState::Interrupted,
                _ => TaskState::Canceled,
            };
            if updated.state.can_transition_to(target) {
                updated.state = target;
            }
            updated.updated_at = Utc::now();
            updated.finished_at = Some(Utc::now());
            let _ = context.tasks.update_task(&updated).await;
            context.events.publish(CoreEvent::TaskChanged(updated));

            // Pause and shutdown keep partial files so the task can resume;
            // an explicit cancel discards staging.
            if target == TaskState::Canceled {
                let _ = context.fs.remove_dir_all(&staging).await;
            }
            return match target {
                TaskState::Paused | TaskState::Interrupted => TaskOutcome::Canceled,
                _ => TaskOutcome::Canceled,
            };
        }

        let mut updated = task.clone();
        let transient = error.is_transient() && updated.attempts + 1 < MAX_ATTEMPTS;
        updated.attempts += 1;
        updated.error = Some(ErrorInfo {
            code: error.kind().as_str().to_string(),
            message: error.info.message.clone(),
        });
        let next = if transient {
            TaskState::Pending
        } else {
            TaskState::Failed
        };
        if updated.state.can_transition_to(next) {
            updated.state = next;
        }
        updated.updated_at = Utc::now();
        if next == TaskState::Failed {
            updated.finished_at = Some(Utc::now());
        }
        let _ = context.tasks.update_task(&updated).await;
        context.events.publish(CoreEvent::TaskChanged(updated));
        if next == TaskState::Failed {
            let _ = context.fs.remove_dir_all(&staging).await;
        }

        return TaskOutcome::Failed {
            error: error.info.clone(),
            transient,
        };
    }

    let mut finalizing = task.clone();
    if finalizing.state.can_transition_to(TaskState::Finalizing) {
        finalizing.state = TaskState::Finalizing;
        finalizing.updated_at = Utc::now();
        let _ = context.tasks.update_task(&finalizing).await;
        context
            .events
            .publish(CoreEvent::TaskChanged(finalizing.clone()));
    }

    let finalizer: &Finalizer = &context.finalizer;
    context.logger.log(
        LogEntry::new(LogLevel::Debug, "scheduler", "finalize started")
            .field("task_id", task.id.to_string()),
    );
    let request = FinalizeRequest {
        task: task.clone(),
        engine_id: job.engine_id.clone(),
        source_url: task.resolved_url().to_string(),
        output_root: output_root.clone(),
        root_id,
        staging: staging.clone(),
        templates: job.naming.clone(),
    };

    let downloaded = sink_downloaded.load(std::sync::atomic::Ordering::Relaxed);
    let total = sink_total.load(std::sync::atomic::Ordering::Relaxed);

    match finalizer.finalize(request).await {
        Ok(entry) => {
            context.logger.log(
                LogEntry::new(LogLevel::Info, "scheduler", "task completed")
                    .field("task_id", task.id.to_string())
                    .field("entry_id", entry.id.to_string()),
            );
            let mut updated = finalizing.clone();
            if updated.state.can_transition_to(TaskState::Completed) {
                updated.state = TaskState::Completed;
            }
            updated.updated_at = Utc::now();
            updated.finished_at = Some(Utc::now());
            updated.error = None;
            let _ = context.tasks.update_task(&updated).await;
            context.events.publish(CoreEvent::TaskChanged(updated));
            context.events.publish(CoreEvent::LibraryChanged(entry));
            TaskOutcome::Completed { downloaded, total }
        }
        Err(error) => {
            context.logger.log(
                LogEntry::new(LogLevel::Warn, "scheduler", "finalize failed")
                    .field("task_id", task.id.to_string())
                    .field("error", error.to_string()),
            );
            let mut updated = finalizing.clone();
            if updated.state.can_transition_to(TaskState::Failed) {
                updated.state = TaskState::Failed;
            }
            updated.error = Some(ErrorInfo {
                code: "finalize.failed".to_string(),
                message: error.to_string(),
            });
            updated.updated_at = Utc::now();
            updated.finished_at = Some(Utc::now());
            let _ = context.tasks.update_task(&updated).await;
            context.events.publish(CoreEvent::TaskChanged(updated));
            TaskOutcome::Failed {
                error: EngineErrorInfo {
                    kind: EngineErrorKind::PathInvalid,
                    message: error.to_string(),
                    detail: None,
                    exit_code: None,
                },
                transient: false,
            }
        }
    }
}

fn sink_item_count(job: &watermelon_domain::Job) -> u32 {
    job.manifest_total.min(u32::MAX as u64) as u32
}

struct TaskSink {
    context: Arc<CoreContext>,
    task_id: TaskId,
    job_id: watermelon_domain::JobId,
    item_index: u32,
    item_count: u32,
    last_emit: std::sync::Mutex<Option<Instant>>,
    downloaded: Arc<std::sync::atomic::AtomicU64>,
    total: Arc<std::sync::atomic::AtomicU64>,
}

impl EventSink for TaskSink {
    fn emit(&self, event: EngineEvent) {
        match event {
            EngineEvent::Progress(mut progress) => {
                if let Some(downloaded) = progress.downloaded_bytes {
                    self.downloaded
                        .store(downloaded, std::sync::atomic::Ordering::Relaxed);
                }
                if let Some(total) = progress.total_bytes {
                    self.total
                        .store(total, std::sync::atomic::Ordering::Relaxed);
                }
                if let Some(speed) = progress.speed_bytes_per_second {
                    self.context.progress.set_speed(self.job_id, speed);
                }
                progress.task_id = self.task_id;
                progress.job_id = self.job_id;
                progress.item_index = self.item_index;
                progress.item_count = self.item_count;
                self.context.progress.update_task(progress.clone());

                let should_emit = {
                    let mut last = match self.last_emit.lock() {
                        Ok(guard) => guard,
                        Err(_) => return,
                    };
                    match *last {
                        Some(at) if at.elapsed() < PROGRESS_INTERVAL => false,
                        _ => {
                            *last = Some(Instant::now());
                            true
                        }
                    }
                };
                if should_emit {
                    self.context
                        .events
                        .publish(CoreEvent::TaskProgress(progress));
                }
            }
            EngineEvent::Warning { code, message } => {
                self.context
                    .events
                    .publish(CoreEvent::Warning(CoreWarning { code, message }));
            }
            _ => {}
        }
    }
}

/// Extracts the host used for per-host limits.
fn host_of(url: &str, playlist_url: Option<&str>, fallback: &str) -> String {
    for value in [Some(url), playlist_url, Some(fallback)]
        .into_iter()
        .flatten()
    {
        if let Ok(parsed) = url::Url::parse(value) {
            if let Some(host) = parsed.host_str() {
                return host.to_ascii_lowercase();
            }
        }
    }
    "unknown".to_string()
}

/// Exposes the task store trait for services that need it.
pub fn task_store(context: &CoreContext) -> &dyn TaskStore {
    context.tasks.as_ref()
}

/// Default progress observation for a task that has not reported yet.
pub fn initial_progress(task: &Task, job_total: u64) -> TaskProgress {
    ProgressCache::initial(
        task.id,
        task.job_id,
        task.index,
        job_total.min(u32::MAX as u64) as u32,
    )
}

/// Marker used when a task is interrupted by shutdown.
pub fn interrupted_progress(task: &Task, job_total: u64) -> TaskProgress {
    let mut progress = initial_progress(task, job_total);
    progress.phase = TransferPhase::Preparing;
    progress
}
