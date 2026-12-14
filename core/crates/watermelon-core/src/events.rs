//! Event bus implementation.
//!
//! Domain events are converted to protocol events here. This is the
//! anti-corruption layer between the domain and the wire contract.

use std::sync::Arc;

use watermelon_ipc::proto::{event, Event};
use watermelon_ipc::CoreEventBus;
use watermelon_ports::{CoreEvent, EventBus};

use crate::mapping;
use crate::preview::PreviewCache;

pub struct DomainEventBus {
    bus: Arc<CoreEventBus>,
    progress: Arc<crate::progress::ProgressCache>,
    previews: Arc<PreviewCache>,
}

impl DomainEventBus {
    pub fn new(
        bus: Arc<CoreEventBus>,
        progress: Arc<crate::progress::ProgressCache>,
        previews: Arc<PreviewCache>,
    ) -> Self {
        Self {
            bus,
            progress,
            previews,
        }
    }
}

impl EventBus for DomainEventBus {
    fn publish(&self, event: CoreEvent) {
        let converted: Option<Event> = match event {
            CoreEvent::JobChanged(job) => {
                let progress = self.progress.get(job.id);
                Some(Event {
                    seq: 0,
                    kind: Some(event::Kind::JobChanged(
                        watermelon_ipc::proto::JobChangedEvent {
                            job: Some(mapping::job_to_dto(&job, progress.as_ref())),
                        },
                    )),
                })
            }
            CoreEvent::TaskChanged(task) => Some(Event {
                seq: 0,
                kind: Some(event::Kind::TaskChanged(
                    watermelon_ipc::proto::TaskChangedEvent {
                        task: Some(mapping::task_to_dto(
                            &task,
                            0,
                            &self.previews.state(task.id),
                            None,
                        )),
                    },
                )),
            }),
            CoreEvent::TaskProgress(progress) => Some(Event {
                seq: 0,
                kind: Some(event::Kind::TaskProgress(mapping::task_progress_to_dto(
                    &progress,
                ))),
            }),
            CoreEvent::JobProgress(progress) => Some(Event {
                seq: 0,
                kind: Some(event::Kind::JobProgress(mapping::job_progress_to_dto(
                    &progress,
                ))),
            }),
            CoreEvent::Probe(probe) => Some(Event {
                seq: 0,
                kind: Some(event::Kind::Probe(mapping::probe_event_to_dto(probe))),
            }),
            CoreEvent::ToolchainChanged(record) => Some(Event {
                seq: 0,
                kind: Some(event::Kind::ToolchainChanged(
                    watermelon_ipc::proto::ToolchainChangedEvent {
                        toolchain: Some(mapping::toolchain_to_dto(&record, &[])),
                    },
                )),
            }),
            CoreEvent::ToolchainInstallProgress {
                stage,
                component,
                downloaded,
                total,
                has_total,
                set_id,
                error,
            } => Some(Event {
                seq: 0,
                kind: Some(event::Kind::ToolchainInstallProgress(
                    watermelon_ipc::proto::ToolchainInstallProgressEvent {
                        stage,
                        component,
                        downloaded,
                        total,
                        has_total,
                        set_id,
                        error: error.unwrap_or_default(),
                    },
                )),
            }),
            CoreEvent::LibraryChanged(entry) => Some(Event {
                seq: 0,
                kind: Some(event::Kind::LibraryChanged(
                    watermelon_ipc::proto::LibraryChangedEvent {
                        entry: Some(mapping::library_entry_to_dto(&entry, None)),
                    },
                )),
            }),
            CoreEvent::SettingsChanged(settings) => Some(Event {
                seq: 0,
                kind: Some(event::Kind::SettingsChanged(
                    watermelon_ipc::proto::SettingsChangedEvent {
                        settings: Some(mapping::settings_to_dto(&settings)),
                    },
                )),
            }),
            CoreEvent::UpdateChanged(status) => Some(Event {
                seq: 0,
                kind: Some(event::Kind::UpdateChanged(
                    watermelon_ipc::proto::UpdateChangedEvent {
                        status: Some(mapping::update_status_to_dto(&status)),
                    },
                )),
            }),
            CoreEvent::JobRemoved(job_id) => Some(Event {
                seq: 0,
                kind: Some(event::Kind::JobRemoved(
                    watermelon_ipc::proto::JobRemovedEvent {
                        job_id: job_id.to_string(),
                    },
                )),
            }),
            CoreEvent::TaskRemoved(task_id) => Some(Event {
                seq: 0,
                kind: Some(event::Kind::TaskRemoved(
                    watermelon_ipc::proto::TaskRemovedEvent {
                        task_id: task_id.to_string(),
                    },
                )),
            }),
            CoreEvent::Warning(warning) => Some(Event {
                seq: 0,
                kind: Some(event::Kind::Warning(watermelon_ipc::proto::WarningEvent {
                    code: warning.code,
                    message: warning.message,
                })),
            }),
            CoreEvent::ShuttingDown { for_update } => Some(Event {
                seq: 0,
                kind: Some(event::Kind::ShuttingDown(
                    watermelon_ipc::proto::ShuttingDownEvent { for_update },
                )),
            }),
        };

        if let Some(event) = converted {
            self.bus.publish(event);
        }
    }
}
