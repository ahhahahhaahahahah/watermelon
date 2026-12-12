//! Engine contract.
//!
//! An engine turns a URL into a manifest and downloads one media item per task.
//! Engines never decide final file names, never write to the library and never
//! own the queue: the core does.

pub mod context;
pub mod descriptor;
pub mod engine;
pub mod error;
pub mod events;

pub use context::{
    EngineContext, ResolvedCookies, ResolvedNetwork, ResolvedProxy, ToolchainPaths, PROXY_ENV_KEYS,
};
pub use descriptor::EngineDescriptor;
pub use engine::{DownloadOutcome, DownloadRequest, Engine, ProbeOutcome, ProbeRequest};
pub use error::EngineError;
pub use events::{EngineEvent, EventSink, NullSink, SharedSink};
