//! Application settings and output roots.
//!
//! Settings are typed. Numeric limits have explicit ranges and nothing is read
//! from environment variables at runtime.

use std::path::PathBuf;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::error::DomainError;
use crate::ids::OutputRootId;
use crate::network::NetworkSettings;

/// Repository slug that owns the release channel.
///
/// The release pipeline injects `WATERMELON_REPOSITORY` at compile time, so a
/// shipped binary always points at the release channel it was published from.
/// A development build without the variable keeps the documented development
/// slug.
pub const REPOSITORY_SLUG: &str = match option_env!("WATERMELON_REPOSITORY") {
    Some(value) => value,
    None => "watermelon-downloader/watermelon",
};

/// True when the repository slug was injected by the release pipeline.
///
/// `verify-config` reads this flag from the same crate the daemon links against,
/// so it validates the value compiled into the shipped binary rather than the
/// environment of the verification tool itself.
pub const REPOSITORY_FROM_ENV: bool = option_env!("WATERMELON_REPOSITORY").is_some();

/// Manifest URL of the release channel compiled into this binary.
///
/// The channel is a build input, not a user setting: a binary can only update
/// itself from the repository it was published from.
pub fn default_update_manifest_url() -> String {
    format!("https://github.com/{REPOSITORY_SLUG}/releases/latest/download/update-manifest.json")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    System,
    Light,
    Dark,
}

impl ThemeMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "system" => Self::System,
            "light" => Self::Light,
            "dark" => Self::Dark,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    System,
    English,
    Russian,
}

impl Language {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::English => "english",
            Self::Russian => "russian",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "system" => Self::System,
            "english" => Self::English,
            "russian" => Self::Russian,
            _ => return None,
        })
    }
}

/// Application settings edited by the user.
///
/// Values that belong to the release channel or to internal retention policy are
/// not part of this structure: the settings page cannot change them and a
/// settings patch cannot reset them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub max_concurrent_tasks: u32,
    pub max_per_host: u32,
    pub materialize_window: u32,
    pub probe_max_items: u32,
    pub autostart: bool,
    pub theme: ThemeMode,
    pub language: Language,
    /// Number of inactive toolchain sets kept on disk after an update.
    pub keep_toolchain_sets: u32,
    /// Output root used when a job does not name one explicitly.
    pub default_output_root: Option<OutputRootId>,
    pub network: NetworkSettings,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            max_concurrent_tasks: 3,
            max_per_host: 2,
            materialize_window: 200,
            probe_max_items: 20_000,
            autostart: false,
            theme: ThemeMode::System,
            language: Language::System,
            keep_toolchain_sets: 3,
            default_output_root: None,
            network: NetworkSettings::default(),
        }
    }
}

impl AppSettings {
    pub fn validate(&self) -> Result<(), DomainError> {
        if !(1..=16).contains(&self.max_concurrent_tasks) {
            return Err(DomainError::InvalidOption {
                field: "max_concurrent_tasks".to_string(),
                reason: "must be between 1 and 16".to_string(),
            });
        }
        if !(1..=8).contains(&self.max_per_host) {
            return Err(DomainError::InvalidOption {
                field: "max_per_host".to_string(),
                reason: "must be between 1 and 8".to_string(),
            });
        }
        if !(10..=5000).contains(&self.materialize_window) {
            return Err(DomainError::InvalidOption {
                field: "materialize_window".to_string(),
                reason: "must be between 10 and 5000".to_string(),
            });
        }
        if !(100..=200_000).contains(&self.probe_max_items) {
            return Err(DomainError::InvalidOption {
                field: "probe_max_items".to_string(),
                reason: "must be between 100 and 200000".to_string(),
            });
        }
        if !(1..=10).contains(&self.keep_toolchain_sets) {
            return Err(DomainError::InvalidOption {
                field: "keep_toolchain_sets".to_string(),
                reason: "must be between 1 and 10".to_string(),
            });
        }
        self.network.validate()?;
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutputRoot {
    pub id: OutputRootId,
    pub path: PathBuf,
    pub created_at: DateTime<Utc>,
}
