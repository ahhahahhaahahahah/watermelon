//! Managed toolchain.
//!
//! The toolchain is a signed, immutable set of versions. Installation downloads
//! every artifact, verifies its SHA-256, unpacks it into a versioned directory,
//! builds a virtual environment for the Python packages and runs offline health
//! checks. A set that fails any check is never activated.

mod archive;
mod health;
mod install;
mod manifest;
mod paths;

pub use health::HealthReport;
pub use install::{InstallProgress, InstalledToolchain, ToolchainManager};
pub use manifest::{
    ComponentKind, ComponentRole, ManifestComponent, ManifestPythonPackage, ToolchainManifest,
    ToolchainSignature, MANIFEST_FORMAT, MANIFEST_PUBLIC_KEY_B64,
};
pub use paths::{ToolchainLayout, ToolchainPathsResolver};

pub use archive::{extract_tar_gz, extract_zip};
