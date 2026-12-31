//! Normalized toolchain installation progress.
//!
//! Resolution and installation emit fine grained steps for individual
//! components. The tracker folds them into one monotonic scale, so every client
//! renders a single progress bar instead of restarting it for each component.

use std::sync::Arc;

/// Fixed denominator of the unified progress scale.
pub const PROGRESS_SCALE: u64 = 1000;

const RESOLVING_START: u64 = 0;
const DOWNLOADING_START: u64 = 50;
const PACKAGES_START: u64 = 600;
const EXTRACTING_START: u64 = 700;
const VENV_START: u64 = 820;
const INSTALLING_START: u64 = 880;
const HEALTH_START: u64 = 960;
const COMPLETED: u64 = 1000;
const DOWNLOADING_SPAN: u64 = 550;
const EXTRACTING_SPAN: u64 = 120;

/// One step emitted by the toolchain manager.
#[derive(Debug, Clone)]
pub enum InstallStep {
    /// Asking upstream channels for their newest release.
    Resolving,
    /// Bytes received for one component archive.
    DownloadingComponent {
        component: String,
        index: usize,
        count: usize,
        downloaded: u64,
        total: u64,
    },
    /// Downloading and resolving Python packages.
    ResolvingPackages,
    /// Unpacking one component archive.
    Extracting {
        component: String,
        index: usize,
        count: usize,
    },
    /// Building the virtual environment.
    CreatingVenv,
    /// Installing resolved Python packages offline.
    InstallingPackages,
    /// Running health checks for the installed set.
    HealthChecking,
    /// The set is installed and activated.
    Completed { set_id: String },
}

/// Unified progress snapshot delivered to clients and the installer.
#[derive(Debug, Clone)]
pub struct InstallProgress {
    pub stage: String,
    pub component: String,
    pub completed: u64,
    pub total: u64,
    pub has_total: bool,
    pub set_id: String,
    pub error: Option<String>,
}

impl InstallProgress {
    /// Failure snapshot with no progress ratio.
    pub fn failed(error: impl Into<String>) -> Self {
        Self {
            stage: "failed".to_string(),
            component: String::new(),
            completed: 0,
            total: 0,
            has_total: false,
            set_id: String::new(),
            error: Some(error.into()),
        }
    }
}

pub type ProgressSink = Arc<dyn Fn(InstallProgress) + Send + Sync>;
pub type InstallStepSink = Arc<dyn Fn(InstallStep) + Send + Sync>;

/// Folds component steps into the fixed unified scale.
///
/// The tracker never lowers the completed value. Late or duplicated callbacks
/// from an HTTP reader therefore cannot move the bar backwards.
pub struct InstallProgressTracker {
    completed: u64,
    total: u64,
}

impl InstallProgressTracker {
    pub fn new() -> Self {
        Self {
            completed: RESOLVING_START,
            total: PROGRESS_SCALE,
        }
    }

    pub fn update(&mut self, step: InstallStep) -> InstallProgress {
        let (stage, component, target, set_id) = match step {
            InstallStep::Resolving => ("resolving", String::new(), RESOLVING_START, String::new()),
            InstallStep::DownloadingComponent {
                component,
                index,
                count,
                downloaded,
                total,
            } => {
                let count = count.max(1) as u64;
                let span = DOWNLOADING_SPAN / count;
                let base = DOWNLOADING_START + span * index as u64;
                let fraction = if total > 0 {
                    (downloaded.min(total) as u128 * span as u128 / total as u128) as u64
                } else {
                    0
                };
                (
                    "downloading",
                    component,
                    base + fraction.min(span),
                    String::new(),
                )
            }
            InstallStep::ResolvingPackages => {
                ("packages", String::new(), PACKAGES_START, String::new())
            }
            InstallStep::Extracting {
                component,
                index,
                count,
            } => {
                let count = count.max(1) as u64;
                let span = EXTRACTING_SPAN / count;
                let target = EXTRACTING_START + span * index as u64;
                ("extracting", component, target, String::new())
            }
            InstallStep::CreatingVenv => ("venv", String::new(), VENV_START, String::new()),
            InstallStep::InstallingPackages => {
                ("installing", String::new(), INSTALLING_START, String::new())
            }
            InstallStep::HealthChecking => ("health", String::new(), HEALTH_START, String::new()),
            InstallStep::Completed { set_id } => {
                ("completed", String::new(), COMPLETED, set_id)
            }
        };
        let completed = target.max(self.completed).min(self.total);
        self.completed = completed;
        InstallProgress {
            stage: stage.to_string(),
            component,
            completed,
            total: self.total,
            has_total: true,
            set_id,
            error: None,
        }
    }
}

impl Default for InstallProgressTracker {
    fn default() -> Self {
        Self::new()
    }
}
