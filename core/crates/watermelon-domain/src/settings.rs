//! Application settings and output roots.
//!
//! Settings are typed. URLs are validated on save, numeric limits have explicit
//! ranges and nothing is read from environment variables at runtime.

use std::path::PathBuf;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::error::DomainError;
use crate::ids::OutputRootId;
use crate::network::NetworkSettings;

/// Repository slug that owns the release channel.
///
/// The release pipeline injects `WATERMELON_REPOSITORY` at compile time, so a
/// shipped binary always points at the release channel it was published from.
/// A development build without the variable keeps the documented development
/// slug; the manifest URLs stay editable from Settings.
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

/// Release tag that holds the managed toolchain and its signed manifest.
///
/// The toolchain lives on its own prerelease so publishing a new application
/// version never moves the toolchain channel, and the `latest` tag always
/// resolves to an application release.
pub const TOOLCHAIN_RELEASE_TAG: &str = "toolchain";

pub fn default_toolchain_manifest_url() -> String {
    format!(
        "https://github.com/{REPOSITORY_SLUG}/releases/download/{TOOLCHAIN_RELEASE_TAG}/toolchain-manifest.json"
    )
}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    System,
    English,
    Russian,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub max_concurrent_tasks: u32,
    pub max_per_host: u32,
    pub materialize_window: u32,
    pub probe_max_items: u32,
    pub notifications_enabled: bool,
    pub minimize_to_tray: bool,
    pub autostart: bool,
    pub theme: ThemeMode,
    pub language: Language,
    pub toolchain_manifest_url: String,
    pub update_manifest_url: String,
    pub check_updates_on_start: bool,
    pub keep_toolchain_sets: u32,
    pub log_retention_days: u32,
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
            notifications_enabled: true,
            minimize_to_tray: true,
            autostart: false,
            theme: ThemeMode::System,
            language: Language::System,
            toolchain_manifest_url: default_toolchain_manifest_url(),
            update_manifest_url: default_update_manifest_url(),
            check_updates_on_start: true,
            keep_toolchain_sets: 3,
            log_retention_days: 14,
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
        if !(1..=365).contains(&self.log_retention_days) {
            return Err(DomainError::InvalidOption {
                field: "log_retention_days".to_string(),
                reason: "must be between 1 and 365".to_string(),
            });
        }
        validate_manifest_url(&self.toolchain_manifest_url, "toolchain_manifest_url")?;
        validate_manifest_url(&self.update_manifest_url, "update_manifest_url")?;
        self.network.validate()?;
        Ok(())
    }
}

/// Manifest URLs must use HTTPS. Loopback HTTP is accepted for local release
/// engineering, where the manifest is served from the same machine.
fn validate_manifest_url(value: &str, field: &str) -> Result<(), DomainError> {
    let parsed = Url::parse(value).map_err(|error| DomainError::InvalidOption {
        field: field.to_string(),
        reason: error.to_string(),
    })?;
    let loopback = parsed
        .host_str()
        .map(|host| host == "127.0.0.1" || host == "localhost")
        .unwrap_or(false);
    if parsed.scheme() != "https" && !(parsed.scheme() == "http" && loopback) {
        return Err(DomainError::InvalidOption {
            field: field.to_string(),
            reason: "manifest url must use https".to_string(),
        });
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutputRoot {
    pub id: OutputRootId,
    pub path: PathBuf,
    pub created_at: DateTime<Utc>,
}
