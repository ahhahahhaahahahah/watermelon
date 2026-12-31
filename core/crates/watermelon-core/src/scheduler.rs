//! Scheduler.
//!
//! One task owns the queue. It materializes tasks from manifests in a bounded
//! window, runs a bounded number of engine processes at once, starts engines,
//! finalizes files and applies retry policy. Task pickup is atomic because the
//! pending query and the state update happen under the same database lock.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use watermelon_application::{FinalizeRequest, Finalizer};
use watermelon_domain::{
    EngineErrorInfo, EngineErrorKind, ErrorInfo, JobId, JobState, LibraryEntry, Task, TaskId,
    TaskState, TransferPhase,
};
use watermelon_engine_api::{DownloadRequest, Engine, EngineEvent, EventSink, SharedSink};
use watermelon_ports::{CoreEvent, LogEntry, LogLevel};

use crate::context::{CoreContext, EngineContextError, ToolchainState};
use crate::services;

const TICK_INTERVAL: Duration = Duration::from_millis(400);
const PROGRESS_INTERVAL: Duration = Duration::from_millis(250);
/// Items materialized from one manifest per tick. A large channel is turned
/// into rows in bounded batches instead of one huge transaction.
const MATERIALIZE_BATCH: usize = 500;
const MAX_ATTEMPTS: u32 = 4;
/// Maximum number of engine processes that may run at once.
///
/// Each task starts its own process tree (yt-dlp, FFmpeg, aria2). A large
/// playlist waits in the queue instead of spawning hundreds of processes and
/// exhausting memory and file handles; the next task starts as a slot frees.
const MAX_CONCURRENT_TASKS: usize = 4;
const SHUTDOWN_GRACE: Duration = Duration::from_secs(30);
/// Upper bound for waiting on a cancelled runner before its staging is removed.
const REMOVE_GRACE: Duration = Duration::from_secs(15);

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
    PauseTask(TaskId),
    ResumeTask(TaskId),
    RetryTask(TaskId),
    RetryFailed(watermelon_domain::JobId),
    /// Removes a job and answers with the store result.
    RemoveJob {
        job_id: JobId,
        completion: oneshot::Sender<Result<(), String>>,
    },
    /// Removes one task and answers with the store result.
    RemoveTask {
        task_id: TaskId,
        completion: oneshot::Sender<Result<(), String>>,
    },
    TaskFinished(TaskFinished),
    Shutdown,
}

#[derive(Debug)]
pub struct TaskFinished {
    pub task_id: TaskId,
    pub job_id: watermelon_domain::JobId,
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
    job_id: JobId,
    cancel: CancellationToken,
    stop_reason: Arc<AtomicU8>,
    /// Set once the engine reports that the transfer finished and the
    /// postprocessing pass started. A pause must not kill that pass.
    postprocessing: Arc<AtomicBool>,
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
            SchedulerCommand::Wake => self.tick().await,
            SchedulerCommand::PauseJob(job_id) => self.pause_job(job_id).await,
            SchedulerCommand::ResumeJob(job_id) => self.resume_job(job_id).await,
            SchedulerCommand::CancelJob(job_id) => self.cancel_job(job_id).await,
            SchedulerCommand::CancelTask(task_id) => self.cancel_task(task_id).await,
            SchedulerCommand::PauseTask(task_id) => self.pause_task(task_id).await,
            SchedulerCommand::ResumeTask(task_id) => self.resume_task(task_id).await,
            SchedulerCommand::RetryTask(task_id) => self.retry_task(task_id).await,
            SchedulerCommand::RetryFailed(job_id) => self.retry_failed(job_id).await,
            SchedulerCommand::RemoveJob { job_id, completion } => {
                let result = self.remove_job(job_id).await;
                let _ = completion.send(result);
            }
            SchedulerCommand::RemoveTask {
                task_id,
                completion,
            } => {
                let result = self.remove_task(task_id).await;
                let _ = completion.send(result);
            }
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
        self.publish_progress();
    }

    /// Publishes one aggregate per job that has a running task.
    ///
    /// Engine ticks arrive far more often than a client can render, so the
    /// aggregate is sampled once per scheduler tick instead of per task event.
    fn publish_progress(&self) {
        let mut jobs: Vec<JobId> = self.active.values().map(|task| task.job_id).collect();
        jobs.sort();
        jobs.dedup();
        for job_id in jobs {
            self.publish_job_progress(job_id);
        }
    }

    fn publish_job_progress(&self, job_id: JobId) {
        if let Some(progress) = self.context.progress.get(job_id) {
            self.context
                .events
                .publish(CoreEvent::JobProgress(progress));
        }
    }

    /// Creates tasks from manifests in bounded windows.
    async fn materialize(&mut self) -> Result<(), String> {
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
            let end = (start + MATERIALIZE_BATCH).min(manifest.items.len());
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

            // The rows and the cursor advance are one transaction, so a crash
            // between them cannot materialize the same items twice.
            let materialized = cursor.materialized + tasks.len() as u32;
            self.context
                .tasks
                .insert_tasks_with_progress(job.id, &tasks, materialized)
                .await
                .map_err(|error| error.to_string())?;

            // Previews are interface state and start with the materialized task,
            // so every task row exists before its thumbnail is ready.
            self.context.previews.ensure_all(&tasks, &manifest).await;
            // Every materialized task enters the queue immediately. Pending
            // playlist items must be visible before they reach a concurrency
            // slot or finish their preview download.
            for task in &tasks {
                self.context
                    .events
                    .publish(CoreEvent::TaskChanged(task.clone()));
            }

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

    /// Starts pending tasks up to the global concurrency limit.
    ///
    /// Each task owns an engine process tree. A bounded number runs at once so
    /// a large playlist waits in the queue instead of exhausting resources; the
    /// next pending task starts on a later tick when a slot frees.
    async fn fill(&mut self) {
        let now = Instant::now();
        let pending = match self.context.tasks.pending_tasks().await {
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
            if self.active.len() >= MAX_CONCURRENT_TASKS {
                break;
            }
            if let Some(at) = self.retry_at.get(&task.id) {
                if *at > now {
                    continue;
                }
                self.retry_at.remove(&task.id);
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

        // A paused or interrupted job keeps its pending tasks queued until the
        // user resumes it. Without this guard pausing a playlist would stop the
        // current item and immediately start the next one.
        if !job_state_allows_start(job.state) {
            return Ok(());
        }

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
                        self.context
                            .progress
                            .task_finished(task.id, task.job_id, true, 0, 0);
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

        let Some(engine) = self.context.engines.get(&job.engine_id) else {
            // An engine id that is no longer registered (for example a job
            // created by a build that shipped the simulation engine) cannot
            // run. Failing the task is the only terminal answer.
            let mut failed = task.clone();
            if failed.state.can_transition_to(TaskState::Failed) {
                failed.state = TaskState::Failed;
            }
            failed.error = Some(ErrorInfo {
                code: "engine.unregistered".to_string(),
                message: format!("engine {} is not registered", job.engine_id),
            });
            failed.updated_at = Utc::now();
            failed.finished_at = Some(Utc::now());
            let _ = self.context.tasks.update_task(&failed).await;
            self.context.events.publish(CoreEvent::TaskChanged(failed));
            self.context
                .progress
                .task_finished(task.id, task.job_id, true, 0, 0);
            self.settle_job(task.job_id).await;
            return Ok(());
        };
        if toolchain.is_none() && !engine.descriptor().required_capabilities.is_empty() {
            return Err(TOOLCHAIN_NOT_READY.to_string());
        }

        let engine = self
            .context
            .engines
            .resolve_for(Some(&job.engine_id), &capabilities)
            .ok_or_else(|| format!("engine {} is not registered", job.engine_id))?;

        // Resolve the output folder before the task becomes running. A missing
        // folder is a terminal result, not a reason to leave a task in the
        // running state with no runner behind it.
        let (output_root, root_id) = match self.resolve_output_root(&job).await {
            Ok(value) => value,
            Err(error) => {
                let mut failed = task.clone();
                if failed.state.can_transition_to(TaskState::Failed) {
                    failed.state = TaskState::Failed;
                }
                failed.error = Some(ErrorInfo {
                    code: "output_root.missing".to_string(),
                    message: error,
                });
                failed.updated_at = Utc::now();
                failed.finished_at = Some(Utc::now());
                let _ = self.context.tasks.update_task(&failed).await;
                self.context.events.publish(CoreEvent::TaskChanged(failed));
                self.context
                    .progress
                    .task_finished(task.id, task.job_id, true, 0, 0);
                self.settle_job(task.job_id).await;
                return Ok(());
            }
        };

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

        // Only a moving job starts its pending tasks. A paused or interrupted
        // job keeps them queued until the user resumes it, otherwise pausing a
        // playlist would not stop the next item from starting.
        if job_state_allows_start(job.state) {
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
        let postprocessing = Arc::new(AtomicBool::new(false));
        let context = self.context.clone();
        let command_tx = self.command_tx.clone();
        let job_id = task.job_id;
        let task_id = task.id;
        let runner_reason = stop_reason.clone();
        let runner_cancel = cancel.clone();
        let runner_postprocessing = postprocessing.clone();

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
                postprocessing: runner_postprocessing,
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
                    outcome,
                }))
                .await;
        });

        self.active.insert(
            task.id,
            ActiveTask {
                job_id: task.job_id,
                cancel,
                stop_reason,
                postprocessing,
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
        if let Some(root_id) = settings.output_root {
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
        Err("no output folder is configured".to_string())
    }

    async fn task_finished(&mut self, finished: TaskFinished) {
        self.active.remove(&finished.task_id);

        // A removed job has no counters and no rows left. A runner that was
        // already in flight must not recreate them.
        if self
            .context
            .store
            .get_job(finished.job_id)
            .await
            .ok()
            .flatten()
            .is_none()
        {
            return;
        }

        match &finished.outcome {
            TaskOutcome::Completed { downloaded, total } => {
                self.context.progress.task_finished(
                    finished.task_id,
                    finished.job_id,
                    false,
                    *downloaded,
                    *total,
                );
            }
            TaskOutcome::Failed { error, transient } => {
                if *transient {
                    // A transient failure is a retry, not a result: the task
                    // keeps its slot and only its live progress is dropped.
                    self.context.progress.task_stopped(finished.task_id);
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
                } else {
                    self.context.progress.task_finished(
                        finished.task_id,
                        finished.job_id,
                        true,
                        0,
                        0,
                    );
                }
                self.context.logger.log(
                    LogEntry::new(LogLevel::Warn, "scheduler", "task failed")
                        .field("task_id", finished.task_id.to_string())
                        .field("kind", error.kind.as_str())
                        .field("message", error.message.clone()),
                );
            }
            TaskOutcome::Canceled => {
                self.context.progress.task_stopped(finished.task_id);
            }
        }

        self.publish_job_progress(finished.job_id);
        self.recompute_job_state(finished.job_id).await;
    }

    /// Recomputes a job from the states of its tasks.
    ///
    /// A job is an aggregate: one paused item keeps the job paused, one
    /// interrupted item keeps it interrupted, and any queued or running item
    /// keeps it active. Only a job with no work left settles into a result, so
    /// removing or pausing one card never leaves the job claiming a result.
    async fn recompute_job_state(&mut self, job_id: watermelon_domain::JobId) {
        let Some(job) = self.context.store.get_job(job_id).await.ok().flatten() else {
            return;
        };
        let active = self
            .context
            .tasks
            .count_in_states(
                job_id,
                &[
                    TaskState::Pending,
                    TaskState::Running,
                    TaskState::Finalizing,
                ],
            )
            .await
            .unwrap_or(0);
        if active > 0 {
            // A pause or interruption is an explicit user state. A finishing
            // sibling must not turn it back into Queued while another task is
            // still winding down; resume_job performs that transition itself.
            return;
        }
        let paused = self
            .context
            .tasks
            .count_in_states(job_id, &[TaskState::Paused])
            .await
            .unwrap_or(0);
        if paused > 0 {
            if job.state != JobState::Paused {
                self.set_job_state(job_id, JobState::Paused).await;
            }
            return;
        }
        let interrupted = self
            .context
            .tasks
            .count_in_states(job_id, &[TaskState::Interrupted])
            .await
            .unwrap_or(0);
        if interrupted > 0 {
            if job.state != JobState::Interrupted {
                self.set_job_state(job_id, JobState::Interrupted).await;
            }
            return;
        }
        self.settle_job(job_id).await;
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
                // The first failed task carries the reason the user can act on.
                // A generic "all tasks failed" would hide a missing tool or a
                // full disk behind an unhelpful sentence.
                let cause = self
                    .context
                    .tasks
                    .tasks_in_states(job_id, &[TaskState::Failed])
                    .await
                    .ok()
                    .and_then(|tasks| tasks.into_iter().find_map(|task| task.error));
                updated.error = Some(ErrorInfo {
                    code: cause
                        .as_ref()
                        .map(|error| error.code.clone())
                        .unwrap_or_else(|| "job.failed".to_string()),
                    message: cause
                        .map(|error| error.message)
                        .unwrap_or_else(|| "all tasks failed".to_string()),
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
            .tasks_in_states(
                job_id,
                &[
                    TaskState::Pending,
                    TaskState::Running,
                    TaskState::Finalizing,
                ],
            )
            .await
        else {
            return;
        };

        for task in tasks {
            if let Some(active) = self.active.get(&task.id) {
                active.stop_reason.store(STOP_PAUSE, Ordering::SeqCst);
                // Postprocessing is one ffmpeg pass that cannot resume halfway:
                // killing it leaves a file ffprobe cannot read. The pause is
                // deferred until the process exits on its own, and the task is
                // parked afterwards with its staging intact.
                if active.postprocessing.load(Ordering::SeqCst) {
                    self.context.logger.log(
                        LogEntry::new(LogLevel::Debug, "scheduler", "pause deferred")
                            .field("task_id", task.id.to_string()),
                    );
                } else {
                    active.cancel.cancel();
                }
                continue;
            }
            let mut updated = task.clone();
            if updated.state.can_transition_to(TaskState::Paused) {
                self.context.progress.task_cleared(task.id, task.job_id);
                updated.state = TaskState::Paused;
                updated.updated_at = Utc::now();
                let _ = self.context.tasks.update_task(&updated).await;
                self.context.events.publish(CoreEvent::TaskChanged(updated));
            }
        }

        self.set_job_state(job_id, JobState::Paused).await;
        self.publish_job_progress(job_id);
    }

    async fn resume_job(&mut self, job_id: watermelon_domain::JobId) {
        // A pause requested during postprocessing is deferred: the process is
        // still running and the task has not been parked yet. Resuming before
        // it exits must cancel the pending pause, otherwise the task would park
        // itself after the job was already queued again.
        let mut deferred = false;
        for active in self.active.values() {
            if active.job_id == job_id
                && active.stop_reason.load(Ordering::SeqCst) == STOP_PAUSE
                && active.postprocessing.load(Ordering::SeqCst)
            {
                active.stop_reason.store(STOP_NONE, Ordering::SeqCst);
                deferred = true;
            }
        }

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
            let was_failed = updated.state == TaskState::Failed;
            if updated.state.can_transition_to(target) {
                self.context.progress.task_cleared(task.id, job_id);
                updated.state = target;
                if was_failed {
                    updated.attempts = 0;
                }
                updated.error = None;
                updated.finished_at = None;
                updated.updated_at = Utc::now();
                let _ = self.context.tasks.update_task(&updated).await;
                self.context.events.publish(CoreEvent::TaskChanged(updated));
            }
        }

        self.set_job_state(job_id, JobState::Queued).await;
        if deferred {
            // The running task will finalize on its own. The job must leave the
            // queue state so the completion transition is accepted.
            self.set_job_state(job_id, JobState::Running).await;
        }
        self.publish_job_progress(job_id);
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
                    TaskState::Finalizing,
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
                self.context.progress.task_cleared(task.id, task.job_id);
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
                self.context.progress.task_cleared(task.id, task.job_id);
                let mut updated = task.clone();
                updated.state = TaskState::Canceled;
                updated.updated_at = Utc::now();
                let _ = self.context.tasks.update_task(&updated).await;
                self.context.events.publish(CoreEvent::TaskChanged(updated));
                self.settle_job(task.job_id).await;
            }
        }
    }

    /// Pauses one task.
    ///
    /// A running task is stopped through its token and parks itself with its
    /// staging intact; a task that is not running moves to the paused state
    /// directly. The job follows the set of its tasks, so a playlist with one
    /// paused item stays usable.
    async fn pause_task(&mut self, task_id: TaskId) {
        if let Some(active) = self.active.get(&task_id) {
            active.stop_reason.store(STOP_PAUSE, Ordering::SeqCst);
            if !active.postprocessing.load(Ordering::SeqCst) {
                active.cancel.cancel();
            }
            return;
        }
        let Ok(Some(task)) = self.context.tasks.get_task(task_id).await else {
            return;
        };
        let mut updated = task.clone();
        if updated.state.can_transition_to(TaskState::Paused) {
            self.context.progress.task_cleared(task.id, task.job_id);
            updated.state = TaskState::Paused;
            updated.updated_at = Utc::now();
            let _ = self.context.tasks.update_task(&updated).await;
            self.context.events.publish(CoreEvent::TaskChanged(updated));
            self.recompute_job_state(task.job_id).await;
        }
    }

    /// Returns one task to the queue.
    async fn resume_task(&mut self, task_id: TaskId) {
        let Ok(Some(task)) = self.context.tasks.get_task(task_id).await else {
            return;
        };
        let mut updated = task.clone();
        if updated.state.can_transition_to(TaskState::Pending) {
            self.context.progress.task_cleared(task.id, task.job_id);
            updated.state = TaskState::Pending;
            updated.attempts = 0;
            updated.error = None;
            updated.finished_at = None;
            updated.updated_at = Utc::now();
            let _ = self.context.tasks.update_task(&updated).await;
            self.context.events.publish(CoreEvent::TaskChanged(updated));
            self.set_job_state(task.job_id, JobState::Queued).await;
        }
    }

    /// Removes one task and every trace of it.
    ///
    /// An active runner is cancelled and awaited first, so its staging is not
    /// deleted under a running process. The downloaded file of a finished task
    /// lives outside staging and stays, together with its library record. When
    /// the last task of a job is removed, the job row goes with it.
    async fn remove_task(&mut self, task_id: TaskId) -> Result<(), String> {
        let Some(task) = self
            .context
            .tasks
            .get_task(task_id)
            .await
            .map_err(|error| error.to_string())?
        else {
            return Ok(());
        };
        let job_id = task.job_id;
        let was_active = matches!(
            task.state,
            TaskState::Pending
                | TaskState::Running
                | TaskState::Finalizing
                | TaskState::Paused
                | TaskState::Interrupted
        );

        if let Some(mut active) = self.active.remove(&task_id) {
            active.stop_reason.store(STOP_CANCEL, Ordering::SeqCst);
            active.cancel.cancel();
            if let Some(handle) = active.handle.take() {
                let _ = tokio::time::timeout(REMOVE_GRACE, handle).await;
            }
        }

        // A runner that was already finalizing can finish while the card is
        // being removed. The user cancelled the item, so the record and the
        // files it produced are discarded as well.
        if was_active {
            self.discard_library(task_id).await;
        }
        self.discard_finalize_plan(task_id).await;

        self.context
            .tasks
            .delete_task(task_id)
            .await
            .map_err(|error| error.to_string())?;
        self.context.previews.remove(task_id);
        self.context.progress.task_cleared(task_id, job_id);
        self.context.events.publish(CoreEvent::TaskRemoved(task_id));

        let remaining = self
            .context
            .store
            .count_tasks(job_id, &[])
            .await
            .unwrap_or(0);
        if remaining > 0 {
            self.recompute_job_state(job_id).await;
            return Ok(());
        }

        if let Ok(Some(job)) = self.context.store.get_job(job_id).await {
            if let Ok((root, _)) = self.resolve_output_root(&job).await {
                let _ = self
                    .context
                    .fs
                    .remove_dir_all(&job_staging_dir(&root, job_id))
                    .await;
            }
        }
        self.context
            .store
            .delete_job(job_id)
            .await
            .map_err(|error| error.to_string())?;
        self.context.progress.clear_job(job_id);
        self.context.events.publish(CoreEvent::JobRemoved(job_id));
        Ok(())
    }

    /// Removes the library record and files of a task the user cancelled.
    ///
    /// A runner that passed the cancellation check can still finalize. The
    /// record would otherwise describe a file the user removed from the queue,
    /// so it is trashed together with its artifacts.
    async fn discard_library(&self, task_id: TaskId) {
        let Ok(entries) = self.context.library.entries_for_tasks(&[task_id]).await else {
            return;
        };
        for entry in entries {
            discard_entry(&self.context, &entry).await;
        }
    }

    /// Discards a pending finalization journal and every target it already moved.
    ///
    /// Removing a task or a job while a finalizer is running must not leave
    /// renamed files without a library row. Targets recorded by the journal are
    /// owned by this task, so they are moved to the recycle bin before the plan
    /// is dropped.
    async fn discard_finalize_plan(&self, task_id: TaskId) {
        discard_plan(&self.context, task_id).await;
    }

    async fn retry_task(&mut self, task_id: TaskId) {
        if let Ok(Some(task)) = self.context.tasks.get_task(task_id).await {
            if task.state.can_transition_to(TaskState::Pending) {
                self.context.progress.task_cleared(task.id, task.job_id);
                let mut updated = task.clone();
                updated.state = TaskState::Pending;
                updated.attempts = 0;
                updated.error = None;
                updated.finished_at = None;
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
                self.context.progress.task_cleared(task.id, job_id);
                updated.state = TaskState::Pending;
                updated.attempts = 0;
                updated.error = None;
                updated.finished_at = None;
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

    /// Removes a job and every trace of it.
    ///
    /// Active runners are cancelled first and awaited, so a process cannot
    /// write into staging after it was deleted. A runner that already passed
    /// the engine call checks its token and the stored job before finalizing,
    /// so no file appears for a job the user removed. Downloaded files that
    /// were already finalized live outside staging and stay untouched.
    async fn remove_job(&mut self, job_id: JobId) -> Result<(), String> {
        let Some(job) = self
            .context
            .store
            .get_job(job_id)
            .await
            .map_err(|error| error.to_string())?
        else {
            return Ok(());
        };
        let output_root = self.resolve_output_root(&job).await.ok();

        let task_ids: Vec<TaskId> = self
            .active
            .iter()
            .filter(|(_, active)| active.job_id == job_id)
            .map(|(task_id, _)| *task_id)
            .collect();
        let mut handles = Vec::with_capacity(task_ids.len());
        for task_id in &task_ids {
            if let Some(mut active) = self.active.remove(task_id) {
                active.stop_reason.store(STOP_CANCEL, Ordering::SeqCst);
                active.cancel.cancel();
                if let Some(handle) = active.handle.take() {
                    handles.push(handle);
                }
            }
        }
        if !handles.is_empty() {
            let _ = tokio::time::timeout(REMOVE_GRACE, async {
                for handle in handles {
                    let _ = handle.await;
                }
            })
            .await;
        }

        for task_id in &task_ids {
            self.discard_library(*task_id).await;
        }
        if let Ok(tasks) = self.context.tasks.list_tasks(job_id, 0, 10_000).await {
            for task in tasks {
                self.discard_finalize_plan(task.id).await;
                self.context.previews.remove(task.id);
            }
        }

        self.context
            .store
            .delete_job(job_id)
            .await
            .map_err(|error| error.to_string())?;
        self.context.progress.clear_job(job_id);

        if let Some((root, _)) = output_root {
            let _ = self
                .context
                .fs
                .remove_dir_all(&job_staging_dir(&root, job_id))
                .await;
        }

        self.context.events.publish(CoreEvent::JobRemoved(job_id));
        Ok(())
    }

    async fn shutdown_active(&mut self) {
        let mut handles: Vec<JoinHandle<()>> = Vec::new();
        for (_, mut active) in self.active.drain() {
            // An explicit pause or cancel keeps its reason. Overwriting it with
            // shutdown would turn a task the user paused into an interrupted
            // one during a quit.
            if active.stop_reason.load(Ordering::SeqCst) == STOP_NONE {
                active.stop_reason.store(STOP_SHUTDOWN, Ordering::SeqCst);
            }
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
    /// Shared with the scheduler so a pause can tell a transfer from the
    /// postprocessing pass that follows it.
    postprocessing: Arc<AtomicBool>,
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
        postprocessing,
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

    let staging = task_staging_dir(&output_root, job.id, task.id);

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
    let mut engine_context = engine_context;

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
        postprocessing,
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

    // A rejected session is repaired from the browser profile and the transfer
    // is repeated once with a fresh cookie file. The retry is bounded: a second
    // rejection is a real authentication failure that reaches the user.
    let mut cookie_retried = false;
    let download_result = loop {
        let refresh_context = engine_context.clone();
        let cookie_session = engine_context.cookies.clone();
        let result = engine
            .download(request.clone(), engine_context, sink.clone())
            .await;

        // A download rotates the site session cookies. Persist the file before
        // the materialized copy is dropped, otherwise the stored jar goes stale
        // after the first request and the next one fails with an authentication
        // wall.
        if let Some(cookies) = &cookie_session {
            if let Err(error) = context.network.persist_materialized(cookies).await {
                context.logger.log(
                    LogEntry::new(LogLevel::Warn, "network", "cookie jar refresh failed")
                        .field("task_id", task.id.to_string())
                        .field("error", error),
                );
            }
        }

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
        if cookie_retried || !rejected {
            break result;
        }
        let Some(jar_id) = cookie_session.as_ref().and_then(|cookies| cookies.jar_id()) else {
            break result;
        };
        match context
            .network
            .refresh(engine.as_ref(), &refresh_context, jar_id)
            .await
        {
            Ok(true) => {}
            Ok(false) => break result,
            Err(error) => {
                context.logger.log(
                    LogEntry::new(LogLevel::Warn, "network", "cookie jar refresh failed")
                        .field("task_id", task.id.to_string())
                        .field("error", error),
                );
                break result;
            }
        }
        engine_context = match context
            .engine_context_with_network_for(
                &engine.descriptor().id,
                toolchain.as_ref(),
                cancel.clone(),
            )
            .await
        {
            Ok(value) => value,
            Err(_) => break result,
        };
        cookie_retried = true;
    };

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
            let target = stop_target(stop_reason.load(Ordering::SeqCst));
            return stop_task(&context, &task, target, &staging).await;
        }

        // A cancelled postprocessing pass leaves a half-written intermediate
        // file that ffprobe cannot read. The first such failure is retried from
        // an empty staging instead of on top of the broken file.
        let clean_retry = error.kind() == EngineErrorKind::Postprocessing && task.attempts == 0;
        if clean_retry {
            let _ = context.fs.remove_dir_all(&staging).await;
            if let Err(error) = context.fs.create_dir_all(&staging).await {
                context.logger.log(
                    LogEntry::new(LogLevel::Error, "scheduler", "staging reset failed")
                        .field("task_id", task.id.to_string())
                        .field("error", error.to_string()),
                );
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
        }

        let mut updated = task.clone();
        let transient =
            clean_retry || (error.is_transient() && updated.attempts + 1 < MAX_ATTEMPTS);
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

    // A removal can land while the engine is finishing. The job row may already
    // be gone, so finalization must not run for it. A pause requested during
    // postprocessing arrives here as a reason without a cancelled token: the
    // process finished on its own, and the task is parked instead of finalized.
    let stop = stop_reason.load(Ordering::SeqCst);
    if cancel.is_cancelled()
        || stop != STOP_NONE
        || context
            .store
            .get_job(task.job_id)
            .await
            .ok()
            .flatten()
            .is_none()
    {
        let target = stop_target(stop);
        return stop_task(&context, &task, target, &staging).await;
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
            let stop = stop_reason.load(Ordering::SeqCst);
            let cancel_requested =
                stop == STOP_CANCEL || (stop == STOP_NONE && cancel.is_cancelled());
            let job_exists = context
                .store
                .get_job(task.job_id)
                .await
                .ok()
                .flatten()
                .is_some();
            if cancel_requested || !job_exists {
                discard_entry(&context, &entry).await;
                return stop_task(&context, &task, TaskState::Canceled, &staging).await;
            }
            // A pause or shutdown requested while finalization was running is
            // deferred: the files are already moved and recorded, so the task
            // completes instead of parking with a duplicate on resume.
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
            let stop = stop_reason.load(Ordering::SeqCst);
            if stop == STOP_CANCEL {
                discard_plan(&context, task.id).await;
                return stop_task(&context, &task, TaskState::Canceled, &staging).await;
            }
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

/// Discards a pending finalization journal and every target it already moved.
///
/// Removing a task, cancelling it while finalization runs or losing the job
/// must not leave renamed files without a library row. Targets recorded by the
/// journal are owned by this task, so they are moved to the recycle bin before
/// the plan is dropped.
async fn discard_plan(context: &CoreContext, task_id: TaskId) {
    let Ok(Some(plan)) = context.finalize_store.load_plan(task_id).await else {
        return;
    };
    for item in &plan.moves {
        if context.fs.exists(&item.target).await {
            if let Err(error) = context.shell.trash(&item.target) {
                context.logger.log(
                    LogEntry::new(LogLevel::Warn, "scheduler", "file removal failed")
                        .field("path", item.target.to_string_lossy().to_string())
                        .field("error", error),
                );
            }
        }
    }
    let _ = context.finalize_store.delete_plan(task_id).await;
}

/// Trashes the artifacts of a finalized entry and removes its library record.
async fn discard_entry(context: &CoreContext, entry: &LibraryEntry) {
    for artifact in &entry.artifacts {
        if let Ok(Some(root)) = context.output_roots.get(artifact.root_id).await {
            let path = root.path.join(artifact.relative_path.to_path_buf());
            if let Err(error) = context.shell.trash(&path) {
                context.logger.log(
                    LogEntry::new(LogLevel::Warn, "scheduler", "file removal failed")
                        .field("path", path.to_string_lossy().to_string())
                        .field("error", error),
                );
            }
        }
    }
    let _ = context.library.delete(entry.id).await;
}

/// Staging directory of one task.
///
/// Staging lives under the output folder so a resumed task keeps its partial
/// file, and so removing a job can discard everything it produced.
fn task_staging_dir(output_root: &Path, job_id: JobId, task_id: TaskId) -> PathBuf {
    job_staging_dir(output_root, job_id).join(task_id.to_string())
}

fn job_staging_dir(output_root: &Path, job_id: JobId) -> PathBuf {
    output_root
        .join(".watermelon")
        .join("staging")
        .join(job_id.to_string())
}

/// Task state that matches the reason a runner was stopped.
fn stop_target(reason: u8) -> TaskState {
    match reason {
        STOP_PAUSE => TaskState::Paused,
        STOP_SHUTDOWN => TaskState::Interrupted,
        _ => TaskState::Canceled,
    }
}

/// Records the stopped state and drops partial files for an explicit cancel.
///
/// Pause and shutdown keep staging so the task can resume; a cancel discards it.
async fn stop_task(
    context: &Arc<CoreContext>,
    task: &Task,
    target: TaskState,
    staging: &Path,
) -> TaskOutcome {
    let mut updated = task.clone();
    if updated.state.can_transition_to(target) {
        updated.state = target;
    }
    updated.updated_at = Utc::now();
    updated.finished_at = Some(Utc::now());
    let _ = context.tasks.update_task(&updated).await;
    context.events.publish(CoreEvent::TaskChanged(updated));
    if target == TaskState::Canceled {
        let _ = context.fs.remove_dir_all(staging).await;
    }
    TaskOutcome::Canceled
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
    /// Shared with the scheduler so a pause can tell a transfer from the
    /// postprocessing pass that follows it.
    postprocessing: Arc<AtomicBool>,
}

impl EventSink for TaskSink {
    fn emit(&self, event: EngineEvent) {
        let EngineEvent::Progress(mut progress) = event else {
            return;
        };
        if progress.phase == TransferPhase::Postprocessing {
            self.postprocessing.store(true, Ordering::SeqCst);
        }
        if let Some(downloaded) = progress.downloaded_bytes {
            self.downloaded
                .store(downloaded, std::sync::atomic::Ordering::Relaxed);
        }
        if let Some(total) = progress.total_bytes {
            self.total
                .store(total, std::sync::atomic::Ordering::Relaxed);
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
}

/// True when a job may start one of its pending tasks.
fn job_state_allows_start(state: JobState) -> bool {
    matches!(state, JobState::Queued | JobState::Running)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_paused_job_does_not_start_its_pending_tasks() {
        assert!(job_state_allows_start(JobState::Queued));
        assert!(job_state_allows_start(JobState::Running));
        assert!(!job_state_allows_start(JobState::Paused));
        assert!(!job_state_allows_start(JobState::Interrupted));
        assert!(!job_state_allows_start(JobState::Canceled));
    }
}
