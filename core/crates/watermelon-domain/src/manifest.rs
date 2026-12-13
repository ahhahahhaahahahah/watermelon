//! Manifest of media items discovered by a probe.
//!
//! A manifest is an ordered list of media items. Tasks are materialized from it
//! in a bounded window, so a channel with a hundred thousand entries does not
//! produce a hundred thousand database rows up front.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaItem {
    pub index: u32,
    pub source_id: String,
    pub url: String,
    pub playlist_url: Option<String>,
    pub playlist_index: Option<u32>,
    pub title: String,
    pub uploader: Option<String>,
    pub duration_seconds: Option<u64>,
    pub thumbnail_url: Option<String>,
    pub already_downloaded: bool,
    /// Video heights the item can be downloaded at, highest first.
    ///
    /// Empty means the probe did not resolve formats, which is the case for
    /// flat playlist entries and search results. Such an item accepts only an
    /// abstract quality.
    #[serde(default)]
    pub video_heights: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobManifest {
    pub items: Vec<MediaItem>,
    pub total: u64,
    pub truncated: bool,
}

impl JobManifest {
    pub fn empty() -> Self {
        Self {
            items: Vec::new(),
            total: 0,
            truncated: false,
        }
    }
}
