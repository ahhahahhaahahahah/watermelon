//! Engine health and error classification shared by adapters.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineErrorKind {
    Network,
    Authentication,
    Cookies,
    RateLimited,
    Unavailable,
    GeoBlocked,
    LiveUnsupported,
    DiskFull,
    PathInvalid,
    Postprocessing,
    ProcessMissing,
    UnsupportedUrl,
    /// The extractor produced no downloadable video or audio stream.
    FormatsUnavailable,
    Canceled,
    Unknown,
}

impl EngineErrorKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Network => "engine.network",
            Self::Authentication => "engine.authentication",
            Self::Cookies => "engine.cookies",
            Self::RateLimited => "engine.rate_limited",
            Self::Unavailable => "engine.unavailable",
            Self::GeoBlocked => "engine.geo_blocked",
            Self::LiveUnsupported => "engine.live_unsupported",
            Self::DiskFull => "engine.disk_full",
            Self::PathInvalid => "engine.path_invalid",
            Self::Postprocessing => "engine.postprocessing",
            Self::ProcessMissing => "engine.process_missing",
            Self::UnsupportedUrl => "engine.unsupported_url",
            Self::FormatsUnavailable => "engine.formats_unavailable",
            Self::Canceled => "engine.canceled",
            Self::Unknown => "engine.unknown",
        }
    }

    /// Temporary failures are retried with backoff. Permanent failures are not.
    pub fn is_transient(self) -> bool {
        matches!(self, Self::Network | Self::RateLimited)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EngineErrorInfo {
    pub kind: EngineErrorKind,
    pub message: String,
    pub detail: Option<String>,
    pub exit_code: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EngineHealth {
    pub healthy: bool,
    pub version: Option<String>,
    pub message: Option<String>,
}
