//! Watermelon core.
//!
//! The core owns the queue, the engines, the database and the library. It runs
//! as a separate process and serves every client over the typed IPC channel.

pub mod api;
pub mod context;
pub mod engine_registry;
pub mod events;
pub mod maintenance;
pub mod mapping;
pub mod network;
pub mod preview;
pub mod probe;
pub mod progress;
pub mod scheduler;
pub mod services;
pub mod update_coordinator;
pub mod updates;

#[cfg(test)]
mod finalizer_tests;

pub use api::ApiService;
pub use context::{CoreContext, EngineContextError};
pub use engine_registry::EngineRegistry;
pub use events::DomainEventBus;
pub use network::{NetworkService, ProxyPasswordUpdate, PROXY_PASSWORD_KEY};
pub use preview::{PreviewCache, PreviewService, PreviewState};
pub use probe::ProbeService;
pub use progress::ProgressCache;
pub use scheduler::{Scheduler, SchedulerCommand};
pub use update_coordinator::UpdateCoordinator;
pub use updates::{clear_restart_marker, read_restart_marker, write_restart_marker, UpdateService};
