//! Ports implemented by infrastructure and platform crates.
//!
//! The core depends only on these traits. Storage, HTTP, processes, secrets and
//! logging are replaceable without touching the domain or the scheduler.

pub mod clock;
pub mod events;
pub mod fs;
pub mod http;
pub mod logs;
pub mod network;
pub mod process;
pub mod secrets;
pub mod shell;
pub mod store;

pub use clock::Clock;
pub use events::{CoreEvent, CoreWarning, EventBus, ProbeEvent};
pub use fs::{FileEntry, FileSystem, FsError};
pub use http::{DownloadProgress, HttpClient, HttpError};
pub use logs::{LogEntry, LogError, LogLevel, Logger};
pub use network::{
    CookieFile, CookieFileGuard, CookieFileLease, CookieVault, NetworkConfigSource, ProxyTest,
    ProxyTester,
};
pub use process::{
    CapturedOutput, LineSink, ProcessError, ProcessResult, ProcessRunner, ProcessSpec, StreamKind,
};
pub use secrets::{SecretError, SecretStore};
pub use shell::Shell;
pub use store::{
    CookieStore, FinalizeMove, FinalizePlan, FinalizeStore, JobStore, LibraryStore,
    MaterializationCursor, OutputRootStore, ProfileStore, SettingsStore, StoreError, TaskStore,
    ToolchainStore,
};
