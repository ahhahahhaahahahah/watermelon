//! Managed toolchain.
//!
//! The toolchain is resolved from the upstream release channels at install
//! time. Installation downloads every artifact, verifies its SHA-256, unpacks it
//! into a versioned directory, builds a virtual environment for the Python
//! packages and runs offline health checks. A set that fails any check is never
//! activated.

mod archive;
mod health;
mod install;
mod manifest;
mod paths;
mod policy;
mod progress;

pub use health::HealthReport;
pub use install::{InstalledToolchain, LatestVersions, ResolvedToolchain, ToolchainManager};
pub use progress::{
    InstallProgress, InstallProgressTracker, InstallStep, InstallStepSink, ProgressSink,
    PROGRESS_SCALE,
};
pub use manifest::{
    ComponentKind, ComponentRole, ManifestComponent, ManifestPythonPackage, ManifestSignature,
    ToolchainManifest, MANIFEST_FORMAT, MANIFEST_PUBLIC_KEY_B64,
};
pub use paths::{ToolchainLayout, ToolchainPathsResolver};
pub use policy::normalize as normalize_package;
pub use policy::ToolchainPolicy;

pub use archive::{extract_tar_gz, extract_zip};
