//! Typed download options.
//!
//! The UI never builds raw command line arguments. It selects values from this
//! model and the engine adapter maps them to its own syntax.

use serde::{Deserialize, Serialize};

use crate::error::DomainError;

/// Requested video quality.
///
/// A concrete height is stored instead of a fixed preset list: a probe reports
/// the heights that actually exist for an item, and the job records the height
/// the user picked. `best` and `audio` are the only abstract choices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Quality {
    #[default]
    Best,
    Audio,
    Height(u32),
}

impl Quality {
    /// Upper bound for a height. It is far above any current video standard and
    /// exists only to reject malformed input.
    pub const MAX_HEIGHT: u32 = 16384;

    /// Heights offered as quick download presets, highest first.
    ///
    /// The catalog is built from this list, so a preset reaches every client
    /// without a protocol change. A probe still reports the heights an item
    /// actually offers; this list only bounds the abstract presets.
    pub const COMMON_HEIGHTS: [u32; 9] = [4320, 2160, 1440, 1080, 720, 480, 360, 240, 144];

    pub fn as_str(self) -> String {
        match self {
            Self::Best => "best".to_string(),
            Self::Audio => "audio".to_string(),
            Self::Height(height) => format!("{height}p"),
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "best" => return Some(Self::Best),
            "audio" => return Some(Self::Audio),
            _ => {}
        }
        let digits = value.strip_suffix('p')?;
        let height = digits.parse::<u32>().ok()?;
        if !(1..=Self::MAX_HEIGHT).contains(&height) {
            return None;
        }
        Some(Self::Height(height))
    }

    pub fn max_height(self) -> Option<u32> {
        match self {
            Self::Height(height) => Some(height),
            Self::Best | Self::Audio => None,
        }
    }

    pub fn is_audio(self) -> bool {
        matches!(self, Self::Audio)
    }
}

impl Serialize for Quality {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(&self.as_str())
    }
}

impl<'de> Deserialize<'de> for Quality {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::parse(&value)
            .ok_or_else(|| serde::de::Error::custom(format!("unknown quality `{value}`")))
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
    /// Every format the engine layer accepts, in display order.
    ///
    /// The download options catalog is built from this list, so a new format
    /// reaches every client without a protocol change.
    pub const ALL: [Self; 5] = [Self::Mp3, Self::M4a, Self::Opus, Self::Flac, Self::Wav];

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
    /// Requested quality. A concrete height is a ceiling, never an exact match.
    pub quality: Quality,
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
    pub rate_limit_kib: Option<u32>,
    pub retries: u32,
    pub concurrent_fragments: u32,
    pub aria2c: Aria2cOptions,
}

impl Default for DownloadOptions {
    fn default() -> Self {
        Self {
            quality: Quality::Best,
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
            rate_limit_kib: None,
            retries: 3,
            concurrent_fragments: 1,
            aria2c: Aria2cOptions::default(),
        }
    }
}

impl DownloadOptions {
    /// Validates user supplied values before a job is created.
    pub fn validate(&self) -> Result<(), DomainError> {
        if let Some(format_id) = &self.format_id {
            if format_id.trim().is_empty() || format_id.len() > 128 {
                return Err(DomainError::InvalidOption {
                    field: "format_id".to_string(),
                    reason: "must be a non-empty identifier".to_string(),
                });
            }
        }

        if let Quality::Height(height) = self.quality {
            if !(1..=Quality::MAX_HEIGHT).contains(&height) {
                return Err(DomainError::InvalidOption {
                    field: "quality".to_string(),
                    reason: format!("height must be between 1 and {}", Quality::MAX_HEIGHT),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_height_roundtrips_through_the_wire_form() {
        assert_eq!(Quality::parse("1080p"), Some(Quality::Height(1080)));
        assert_eq!(Quality::Height(720).as_str(), "720p");
        assert_eq!(Quality::parse("best"), Some(Quality::Best));
        assert_eq!(Quality::parse("audio"), Some(Quality::Audio));
    }

    #[test]
    fn an_out_of_range_height_is_rejected() {
        assert!(Quality::parse("0p").is_none());
        assert!(Quality::parse(&format!("{}p", Quality::MAX_HEIGHT + 1)).is_none());
    }

    #[test]
    fn fragment_and_connection_bounds_are_validated() {
        let mut options = DownloadOptions {
            concurrent_fragments: 0,
            ..DownloadOptions::default()
        };
        assert!(options.validate().is_err());
        options.concurrent_fragments = 33;
        assert!(options.validate().is_err());
        options.concurrent_fragments = 4;
        options.aria2c.enabled = true;
        options.aria2c.connections = 0;
        assert!(options.validate().is_err());
    }

    #[test]
    fn an_empty_format_identifier_is_rejected() {
        let options = DownloadOptions {
            format_id: Some("  ".to_string()),
            ..DownloadOptions::default()
        };
        assert!(options.validate().is_err());
    }
}
