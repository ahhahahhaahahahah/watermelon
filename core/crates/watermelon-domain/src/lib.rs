//! Domain model of Watermelon.
//!
//! This crate contains entities, value objects, state machines and naming
//! rules. It has no dependency on storage, networking, processes or UI, so the
//! rules can be exercised and reused by any host.

pub mod artifact;
pub mod capability;
pub mod cookies;
pub mod engine;
pub mod error;
pub mod ids;
pub mod job;
pub mod library;
pub mod manifest;
pub mod naming;
pub mod network;
pub mod options;
pub mod profile;
pub mod progress;
pub mod settings;
pub mod state;
pub mod task;
pub mod toolchain;
pub mod updates;
pub mod version;

pub use artifact::{Artifact, ArtifactKind};
pub use capability::{Capability, CapabilitySet};
pub use cookies::{CookieBrowser, CookieJar, CookieJarSource, ParsedCookie, ParsedCookieJar};
pub use engine::{EngineErrorInfo, EngineErrorKind, EngineHealth};
pub use error::DomainError;
pub use ids::{
    ArtifactId, CookieJarId, JobId, LibraryEntryId, OutputRootId, ProbeId, ProfileId, RequestId,
    TaskId, ToolchainSetId,
};
pub use job::{EngineId, ErrorInfo, Job, JobSource};
pub use library::LibraryEntry;
pub use manifest::{JobManifest, MediaItem};
pub use naming::{render_path, NamingTemplates, SafeRelativePath, Template, TemplateContext};
pub use network::{
    CookieMode, CookieSettings, NetworkSettings, ProxyEndpoint, ProxyMode, ProxyScheme,
    ProxySettings,
};
pub use options::{
    Aria2cOptions, AudioFormat, Container, DownloadOptions, Quality, SponsorBlockMode,
};
pub use profile::Profile;
pub use progress::{JobProgress, TaskProgress, TransferPhase};
pub use settings::{
    default_update_manifest_url, AppSettings, Language, OutputRoot, QuickDownloadSettings,
    ThemeMode, REPOSITORY_FROM_ENV, REPOSITORY_SLUG,
};
pub use state::{JobState, TaskState};
pub use task::Task;
pub use toolchain::{ToolchainComponentRecord, ToolchainRecord};
pub use updates::{UpdateApplication, UpdateState, UpdateStatus, UpdateToolchain};
pub use version::{check_version, VersionCompatibility, VersionKey};
