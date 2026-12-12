//! Typed download options.
//!
//! The UI never builds raw command line arguments. It selects values from this
//! model and the engine adapter maps them to its own syntax.

use serde::{Deserialize, Serialize};
use url::Url;

use crate::error::DomainError;
use crate::ids::OutputRootId;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FormatPreset {
    #[default]
    Best,
    P2160,
    P1440,
    P1080,
    P720,
    P480,
    Audio,
}

impl FormatPreset {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Best => "best",
            Self::P2160 => "2160p",
            Self::P1440 => "1440p",
            Self::P1080 => "1080p",
            Self::P720 => "720p",
            Self::P480 => "480p",
            Self::Audio => "audio",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "best" => Self::Best,
            "2160p" => Self::P2160,
            "1440p" => Self::P1440,
            "1080p" => Self::P1080,
            "720p" => Self::P720,
            "480p" => Self::P480,
            "audio" => Self::Audio,
            _ => return None,
        })
    }

    pub fn max_height(self) -> Option<u32> {
        match self {
            Self::P2160 => Some(2160),
            Self::P1440 => Some(1440),
            Self::P1080 => Some(1080),
            Self::P720 => Some(720),
            Self::P480 => Some(480),
            Self::Best | Self::Audio => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Container {
    Mp4,
    Mkv,
    Webm,
}

impl Container {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Mp4 => "mp4",
            Self::Mkv => "mkv",
            Self::Webm => "webm",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "mp4" => Self::Mp4,
            "mkv" => Self::Mkv,
            "webm" => Self::Webm,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioFormat {
    #[default]
    Mp3,
    M4a,
    Opus,
    Flac,
    Wav,
}

impl AudioFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Mp3 => "mp3",
            Self::M4a => "m4a",
            Self::Opus => "opus",
            Self::Flac => "flac",
            Self::Wav => "wav",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "mp3" => Self::Mp3,
            "m4a" => Self::M4a,
            "opus" => Self::Opus,
            "flac" => Self::Flac,
            "wav" => Self::Wav,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind", content = "value")]
pub enum CookieSource {
    #[default]
    None,
    Browser(String),
    File(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SponsorBlockMode {
    #[default]
    Disabled,
    Mark,
    Remove,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Aria2cOptions {
    pub enabled: bool,
    pub connections: u32,
    pub split: u32,
    pub min_split_size_mb: u32,
}

impl Default for Aria2cOptions {
    fn default() -> Self {
        Self {
            enabled: false,
            connections: 4,
            split: 4,
            min_split_size_mb: 1,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DownloadOptions {
    pub format_preset: FormatPreset,
    pub format_id: Option<String>,
    pub container: Option<Container>,
    pub audio_format: AudioFormat,
    pub write_subs: bool,
    pub sub_languages: Vec<String>,
    pub embed_subs: bool,
    pub write_thumbnail: bool,
    pub embed_thumbnail: bool,
    pub embed_metadata: bool,
    pub embed_chapters: bool,
    pub sponsorblock: SponsorBlockMode,
    pub cookies: CookieSource,
    pub proxy: Option<String>,
    pub impersonate: Option<String>,
    pub rate_limit_kib: Option<u32>,
    pub retries: u32,
    pub concurrent_fragments: u32,
    pub aria2c: Aria2cOptions,
    pub output_root_id: Option<OutputRootId>,
}

impl Default for DownloadOptions {
    fn default() -> Self {
        Self {
            format_preset: FormatPreset::Best,
            format_id: None,
            container: None,
            audio_format: AudioFormat::Mp3,
            write_subs: false,
            sub_languages: vec!["en".to_string()],
            embed_subs: false,
            write_thumbnail: false,
            embed_thumbnail: false,
            embed_metadata: true,
            embed_chapters: false,
            sponsorblock: SponsorBlockMode::Disabled,
            cookies: CookieSource::None,
            proxy: None,
            impersonate: None,
            rate_limit_kib: None,
            retries: 3,
            concurrent_fragments: 1,
            aria2c: Aria2cOptions::default(),
            output_root_id: None,
        }
    }
}

impl DownloadOptions {
    /// Validates user supplied values before a job is created.
    pub fn validate(&self) -> Result<(), DomainError> {
        if let Some(proxy) = &self.proxy {
            let parsed = Url::parse(proxy).map_err(|error| DomainError::InvalidOption {
                field: "proxy".to_string(),
                reason: error.to_string(),
            })?;
            if !matches!(parsed.scheme(), "http" | "https" | "socks5" | "socks5h") {
                return Err(DomainError::InvalidOption {
                    field: "proxy".to_string(),
                    reason: "scheme must be http, https, socks5 or socks5h".to_string(),
                });
            }
        }

        if let Some(format_id) = &self.format_id {
            if format_id.trim().is_empty() || format_id.len() > 128 {
                return Err(DomainError::InvalidOption {
                    field: "format_id".to_string(),
                    reason: "must be a non-empty identifier".to_string(),
                });
            }
        }

        if let Some(rate) = self.rate_limit_kib {
            if rate == 0 {
                return Err(DomainError::InvalidOption {
                    field: "rate_limit_kib".to_string(),
                    reason: "must be greater than zero".to_string(),
                });
            }
        }

        if self.retries > 20 {
            return Err(DomainError::InvalidOption {
                field: "retries".to_string(),
                reason: "must not exceed 20".to_string(),
            });
        }

        if !(1..=32).contains(&self.concurrent_fragments) {
            return Err(DomainError::InvalidOption {
                field: "concurrent_fragments".to_string(),
                reason: "must be between 1 and 32".to_string(),
            });
        }

        if self.aria2c.enabled {
            if !(1..=16).contains(&self.aria2c.connections) {
                return Err(DomainError::InvalidOption {
                    field: "aria2c.connections".to_string(),
                    reason: "must be between 1 and 16".to_string(),
                });
            }
            if !(1..=16).contains(&self.aria2c.split) {
                return Err(DomainError::InvalidOption {
                    field: "aria2c.split".to_string(),
                    reason: "must be between 1 and 16".to_string(),
                });
            }
            if self.aria2c.min_split_size_mb == 0 {
                return Err(DomainError::InvalidOption {
                    field: "aria2c.min_split_size_mb".to_string(),
                    reason: "must be greater than zero".to_string(),
                });
            }
        }

        if let CookieSource::Browser(name) = &self.cookies {
            if name.trim().is_empty() {
                return Err(DomainError::InvalidOption {
                    field: "cookies".to_string(),
                    reason: "browser name must not be empty".to_string(),
                });
            }
        }

        if let CookieSource::File(path) = &self.cookies {
            if path.trim().is_empty() {
                return Err(DomainError::InvalidOption {
                    field: "cookies".to_string(),
                    reason: "cookie file path must not be empty".to_string(),
                });
            }
        }

        for language in &self.sub_languages {
            if language.trim().is_empty() || language.len() > 32 {
                return Err(DomainError::InvalidOption {
                    field: "sub_languages".to_string(),
                    reason: "language tags must be non-empty and short".to_string(),
                });
            }
        }

        Ok(())
    }
}
