//! Engine events.
//!
//! Engines emit observations. The scheduler maps them to core events, applies
//! throttling and persists state transitions.

use std::sync::Arc;

use watermelon_domain::{ArtifactKind, MediaItem, TaskProgress};

#[derive(Debug, Clone)]
pub enum EngineEvent {
    Progress(TaskProgress),
    ProbeProgress {
        received: u64,
        total_hint: Option<u64>,
    },
    ProbeItem {
        item: MediaItem,
        received: u64,
        total_hint: Option<u64>,
    },
    Artifact {
        relative_path: String,
        kind: ArtifactKind,
    },
    Warning {
        code: String,
        message: String,
    },
}

pub trait EventSink: Send + Sync {
    fn emit(&self, event: EngineEvent);
}

/// A sink that ignores everything, useful for health checks and simulations.
pub struct NullSink;

impl EventSink for NullSink {
    fn emit(&self, _event: EngineEvent) {}
}

pub type SharedSink = Arc<dyn EventSink>;
