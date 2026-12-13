//! Toolchain capabilities.
//!
//! Capabilities describe what the installed toolchain can actually do. The UI
//! hides options that cannot work and job creation rejects them with a stable
//! code instead of failing in the middle of a download.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    Python,
    YtDlp,
    Ffmpeg,
    Ffprobe,
    Deno,
    Aria2c,
    CurlCffi,
    Mutagen,
    /// JavaScript challenge solver used by the YouTube extractor.
    Ejs,
}

impl Capability {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Python => "python",
            Self::YtDlp => "yt_dlp",
            Self::Ffmpeg => "ffmpeg",
            Self::Ffprobe => "ffprobe",
            Self::Deno => "deno",
            Self::Aria2c => "aria2c",
            Self::CurlCffi => "curl_cffi",
            Self::Mutagen => "mutagen",
            Self::Ejs => "ejs",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "python" => Self::Python,
            "yt_dlp" => Self::YtDlp,
            "ffmpeg" => Self::Ffmpeg,
            "ffprobe" => Self::Ffprobe,
            "deno" => Self::Deno,
            "aria2c" => Self::Aria2c,
            "curl_cffi" => Self::CurlCffi,
            "mutagen" => Self::Mutagen,
            "ejs" => Self::Ejs,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CapabilitySet {
    values: BTreeSet<Capability>,
}

impl CapabilitySet {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, capability: Capability) {
        self.values.insert(capability);
    }

    pub fn remove(&mut self, capability: Capability) {
        self.values.remove(&capability);
    }

    pub fn contains(&self, capability: Capability) -> bool {
        self.values.contains(&capability)
    }

    pub fn missing(&self, required: &[Capability]) -> Vec<Capability> {
        required
            .iter()
            .copied()
            .filter(|capability| !self.values.contains(capability))
            .collect()
    }

    pub fn iter(&self) -> impl Iterator<Item = Capability> + '_ {
        self.values.iter().copied()
    }

    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }
}
