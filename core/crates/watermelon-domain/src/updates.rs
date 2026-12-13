//! Application and toolchain update state.
//!
//! The update coordinator owns the transition between states. The enum is
//! serialized as a stable snake_case string on the wire, so a client never
//! depends on numeric enum values.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateState {
    #[default]
    Idle,
    Checking,
    DownloadingApplication,
    InstallingToolchain,
    Restarting,
    Completed,
    Failed,
}

impl UpdateState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Checking => "checking",
            Self::DownloadingApplication => "downloading_application",
            Self::InstallingToolchain => "installing_toolchain",
            Self::Restarting => "restarting",
            Self::Completed => "completed",
            Self::Failed => "failed",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "idle" => Self::Idle,
            "checking" => Self::Checking,
            "downloading_application" => Self::DownloadingApplication,
            "installing_toolchain" => Self::InstallingToolchain,
            "restarting" => Self::Restarting,
            "completed" => Self::Completed,
            "failed" => Self::Failed,
            _ => return None,
        })
    }
}

/// State of the application release channel.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateApplication {
    pub current_version: String,
    pub available_version: String,
    pub notes: String,
    pub update_available: bool,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub has_progress: bool,
    pub error: String,
}

/// State of the managed toolchain relative to the upstream channels.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateToolchain {
    pub installed: bool,
    pub update_available: bool,
    pub changed_components: Vec<String>,
    pub set_id: String,
    pub error: String,
}

/// Combined update status reported to every client.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateStatus {
    pub state: UpdateState,
    pub application: UpdateApplication,
    pub toolchain: UpdateToolchain,
    pub error: String,
    /// True after an installer replaced the files and the new build has not
    /// confirmed that its data is loaded. The window stays covered until the
    /// client sends `update_ready`.
    pub restart_pending: bool,
    /// Stable code describing why the previous update did not finish.
    pub restart_error: String,
}
