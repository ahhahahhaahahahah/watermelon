//! Engine execution context.
//!
//! Engines receive resolved tool paths, the capability set, a process runner and
//! a cancellation token. They never search PATH on their own and never read
//! environment variables to discover tools.

use std::path::PathBuf;
use std::sync::Arc;

use tokio_util::sync::CancellationToken;
use watermelon_domain::CapabilitySet;
use watermelon_ports::{FileSystem, ProcessRunner};

#[derive(Debug, Clone)]
pub struct ToolchainPaths {
    pub set_id: String,
    pub python: PathBuf,
    pub venv_python: PathBuf,
    pub ffmpeg: PathBuf,
    pub ffprobe: PathBuf,
    pub ffmpeg_dir: PathBuf,
    pub deno: Option<PathBuf>,
    pub aria2c: Option<PathBuf>,
    /// Directories that must be prepended to PATH for the child process.
    pub bin_dirs: Vec<PathBuf>,
}

impl ToolchainPaths {
    /// Builds a PATH value that starts with the managed directories and keeps
    /// the system PATH so Windows can still resolve its own DLLs.
    pub fn path_value(&self) -> String {
        let mut parts: Vec<String> = self
            .bin_dirs
            .iter()
            .map(|path| path.to_string_lossy().to_string())
            .collect();
        if let Ok(system) = std::env::var("PATH") {
            parts.push(system);
        }
        parts.join(";")
    }
}

#[derive(Clone)]
pub struct EngineContext {
    pub paths: ToolchainPaths,
    pub capabilities: CapabilitySet,
    pub process: Arc<dyn ProcessRunner>,
    pub fs: Arc<dyn FileSystem>,
    pub cancel: CancellationToken,
    pub data_dir: PathBuf,
}
