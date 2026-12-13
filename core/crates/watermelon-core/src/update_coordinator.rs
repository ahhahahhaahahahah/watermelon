//! Update coordination.
//!
//! One coordinator owns the whole check-and-install pass. The maintenance loop
//! and the settings button call the same path: a found application update is
//! downloaded and the installer is launched without asking for confirmation,
//! and a found toolchain update is installed and activated in place. A single
//! gate keeps two passes from running at once.

use std::sync::Arc;

use tokio::sync::{mpsc, Mutex, OwnedMutexGuard, RwLock};
use tokio_util::sync::CancellationToken;
use watermelon_domain::{UpdateApplication, UpdateState, UpdateStatus, UpdateToolchain};
use watermelon_ports::{CoreEvent, DownloadProgress, LogEntry, LogLevel};
use watermelon_toolchain::ProgressSink;

use crate::context::CoreContext;
use crate::scheduler::SchedulerCommand;
use crate::services;
use crate::updates::{UpdateRelease, UpdateService};

pub struct UpdateCoordinator {
    context: Arc<CoreContext>,
    scheduler: mpsc::Sender<SchedulerCommand>,
    shutdown: CancellationToken,
    updates: UpdateService,
    status: Arc<RwLock<UpdateStatus>>,
    gate: Arc<Mutex<()>>,
}

impl UpdateCoordinator {
    pub fn new(
        context: Arc<CoreContext>,
        scheduler: mpsc::Sender<SchedulerCommand>,
        shutdown: CancellationToken,
    ) -> Arc<Self> {
        let updates = UpdateService::new(
            context.http.clone(),
            context.logger.clone(),
            context.data_dir.clone(),
        );
        let initial = UpdateStatus {
            application: UpdateApplication {
                current_version: env!("CARGO_PKG_VERSION").to_string(),
                ..UpdateApplication::default()
            },
            ..UpdateStatus::default()
        };
        Arc::new(Self {
            context,
            scheduler,
            shutdown,
            updates,
            status: Arc::new(RwLock::new(initial)),
            gate: Arc::new(Mutex::new(())),
        })
    }

    pub async fn status(&self) -> UpdateStatus {
        self.status.read().await.clone()
    }

    /// Starts a check-and-install pass and returns the current status.
    ///
    /// The caller does not wait for the pass: progress arrives as
    /// `UpdateChanged` events. A second call while a pass is running returns
    /// the status of the running pass instead of starting another one.
    pub async fn run(self: &Arc<Self>) -> UpdateStatus {
        if let Ok(guard) = self.gate.clone().try_lock_owned() {
            self.set_state(UpdateState::Checking).await;
            let coordinator = self.clone();
            tokio::spawn(async move {
                coordinator.execute_locked(guard).await;
            });
        }
        self.status().await
    }

    /// Runs a check-and-install pass and waits for it.
    ///
    /// The maintenance loop uses this form, because its next tick must not
    /// overlap the previous pass.
    pub async fn execute(self: &Arc<Self>) -> UpdateStatus {
        match self.gate.clone().try_lock_owned() {
            Ok(guard) => self.execute_locked(guard).await,
            Err(_) => self.status().await,
        }
    }

    async fn execute_locked(&self, _guard: OwnedMutexGuard<()>) -> UpdateStatus {
        self.set_state(UpdateState::Checking).await;

        // Both channels are independent, so they are queried at the same time.
        let (release, check) = tokio::join!(
            self.updates.info(),
            services::check_toolchain(&self.context)
        );
        self.publish_toolchain(&check).await;

        match release {
            Ok(release) => {
                self.publish_application(&release).await;
                if release.available {
                    self.set_state(UpdateState::DownloadingApplication).await;

                    match self
                        .updates
                        .download(&release.version, self.download_progress())
                        .await
                    {
                        Ok(installer) => {
                            self.set_state(UpdateState::Restarting).await;
                            let _ = self.scheduler.send(SchedulerCommand::Shutdown).await;
                            match std::process::Command::new(&installer)
                                .arg("/SILENT")
                                .spawn()
                            {
                                Ok(_) => {
                                    self.context.logger.log(
                                        LogEntry::new(
                                            LogLevel::Info,
                                            "updates",
                                            "installer started",
                                        )
                                        .field("version", release.version.clone()),
                                    );
                                    self.context
                                        .events
                                        .publish(CoreEvent::ShuttingDown { for_update: true });
                                    self.shutdown.cancel();
                                    return self.status().await;
                                }
                                Err(error) => {
                                    self.fail_application(format!(
                                        "cannot start the installer: {error}"
                                    ))
                                    .await;
                                }
                            }
                        }
                        Err(error) => self.fail_application(error).await,
                    }
                }
            }
            Err(error) => self.fail_application(error).await,
        }

        // No restart is pending, so the toolchain can be updated in place.
        self.set_state(UpdateState::InstallingToolchain).await;
        let events = self.context.events.clone();
        let sink: ProgressSink =
            Arc::new(move |step| events.publish(services::install_progress_event(step)));
        match services::install_toolchain(&self.context, sink, self.shutdown.clone()).await {
            Ok(outcome) => {
                let changed = outcome.changed_components.clone();
                let set_id = outcome.record.set_id.clone();
                self.mutate(|status| {
                    status.toolchain = UpdateToolchain {
                        installed: true,
                        update_available: false,
                        changed_components: changed,
                        set_id,
                        error: String::new(),
                    };
                    status.state = UpdateState::Completed;
                    status.error.clear();
                })
                .await;
            }
            Err(error) => {
                self.context.logger.log(
                    LogEntry::new(LogLevel::Warn, "updates", "toolchain update failed")
                        .field("error", error.clone()),
                );
                self.mutate(|status| {
                    status.toolchain.error = error.clone();
                    status.state = UpdateState::Failed;
                    status.error = error.clone();
                })
                .await;
            }
        }

        self.status().await
    }

    /// Publishes download progress without blocking the HTTP reader.
    fn download_progress(&self) -> Option<DownloadProgress> {
        let status = self.status.clone();
        let events = self.context.events.clone();
        Some(Arc::new(move |downloaded, total| {
            if let Ok(mut guard) = status.try_write() {
                let application = &mut guard.application;
                application.downloaded_bytes = downloaded;
                application.total_bytes = total;
                application.has_progress = total > 0;
                let snapshot = guard.clone();
                drop(guard);
                events.publish(CoreEvent::UpdateChanged(snapshot));
            }
        }))
    }

    async fn publish_application(&self, release: &UpdateRelease) {
        self.mutate(|status| {
            status.application = UpdateApplication {
                current_version: release.current_version.clone(),
                available_version: release.version.clone(),
                notes: release.notes.clone(),
                update_available: release.available,
                downloaded_bytes: 0,
                total_bytes: 0,
                has_progress: false,
                error: String::new(),
            };
            status.error.clear();
        })
        .await;
    }

    async fn publish_toolchain(&self, check: &services::ToolchainCheck) {
        self.mutate(|status| {
            status.toolchain = UpdateToolchain {
                installed: check.installed,
                update_available: check.update_available,
                changed_components: check.changed_components.clone(),
                set_id: check.set_id.clone(),
                error: check.error.clone(),
            };
        })
        .await;
    }

    async fn fail_application(&self, error: String) {
        self.context.logger.log(
            LogEntry::new(LogLevel::Warn, "updates", "application update failed")
                .field("error", error.clone()),
        );
        self.mutate(|status| {
            status.application.error = error.clone();
            status.state = UpdateState::Failed;
            status.error = error.clone();
        })
        .await;
    }

    async fn set_state(&self, state: UpdateState) {
        self.mutate(|status| status.state = state).await;
    }

    async fn mutate<F>(&self, change: F)
    where
        F: FnOnce(&mut UpdateStatus),
    {
        let snapshot = {
            let mut guard = self.status.write().await;
            change(&mut guard);
            guard.clone()
        };
        self.context
            .events
            .publish(CoreEvent::UpdateChanged(snapshot));
    }
}
