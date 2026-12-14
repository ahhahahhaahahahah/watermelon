//! Application settings and output roots.
//!
//! Settings are typed. Values have explicit ranges and nothing is read from
//! environment variables at runtime.

use std::path::PathBuf;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::error::DomainError;
use crate::ids::OutputRootId;
use crate::network::NetworkSettings;
use crate::options::{AudioFormat, Quality};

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

/// Defaults a quick download uses when the user provides only a link.
///
/// The parameters card owns these values, and the core applies them when it
/// probes and creates the job itself, so a headless client gets the same result
/// as the desktop composer. A quick download never carries options on the wire:
/// the stored set is the only description of what the user asked for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct QuickDownloadSettings {
    /// Cap the height instead of taking the best available stream.
    pub height_cap: bool,
    /// Highest height a capped quick download may pick.
    pub height: u32,
    /// Remove sponsor segments with SponsorBlock.
    pub remove_ads: bool,
    /// Extract the audio track instead of downloading the video stream.
    pub audio_only: bool,
    /// Container used when the audio track is extracted.
    pub audio_format: AudioFormat,
}

impl Default for QuickDownloadSettings {
    fn default() -> Self {
        Self {
            height_cap: false,
            height: 1080,
            remove_ads: false,
            audio_only: false,
            audio_format: AudioFormat::default(),
        }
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
    pub autostart: bool,
    pub theme: ThemeMode,
    pub language: Language,
    /// Number of inactive toolchain sets kept on disk after an update.
    pub keep_toolchain_sets: u32,
    /// Active output folder. Every new job writes here. The record is kept when
    /// the folder changes so artifacts of earlier downloads stay addressable.
    pub output_root: Option<OutputRootId>,
    pub network: NetworkSettings,
    /// Defaults applied by a quick download.
    pub quick_download: QuickDownloadSettings,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            autostart: false,
            theme: ThemeMode::System,
            language: Language::System,
            keep_toolchain_sets: 3,
            output_root: None,
            network: NetworkSettings::default(),
            quick_download: QuickDownloadSettings::default(),
        }
    }
}

impl AppSettings {
    pub fn validate(&self) -> Result<(), DomainError> {
        if !(1..=10).contains(&self.keep_toolchain_sets) {
            return Err(DomainError::InvalidOption {
                field: "keep_toolchain_sets".to_string(),
                reason: "must be between 1 and 10".to_string(),
            });
        }
        if !(1..=Quality::MAX_HEIGHT).contains(&self.quick_download.height) {
            return Err(DomainError::InvalidOption {
                field: "quick_download.height".to_string(),
                reason: format!("height must be between 1 and {}", Quality::MAX_HEIGHT),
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
