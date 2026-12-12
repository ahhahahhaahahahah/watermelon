//! Artifacts produced by a task and stored in the library.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::ids::{ArtifactId, LibraryEntryId, OutputRootId, TaskId};
use crate::naming::SafeRelativePath;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactKind {
    Video,
    Audio,
    Subtitle,
    Thumbnail,
    Metadata,
    Other,
}

impl ArtifactKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Video => "video",
            Self::Audio => "audio",
            Self::Subtitle => "subtitle",
            Self::Thumbnail => "thumbnail",
            Self::Metadata => "metadata",
            Self::Other => "other",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "video" => Self::Video,
            "audio" => Self::Audio,
            "subtitle" => Self::Subtitle,
            "thumbnail" => Self::Thumbnail,
            "metadata" => Self::Metadata,
            "other" => Self::Other,
            _ => return None,
        })
    }

    /// Classifies a file by extension. The classification is intentionally
    /// conservative: unknown files stay `Other` and are preserved.
    pub fn from_extension(extension: &str) -> Self {
        match extension.to_ascii_lowercase().as_str() {
            "mp4" | "mkv" | "webm" | "mov" | "avi" | "flv" | "ts" => Self::Video,
            "mp3" | "m4a" | "opus" | "flac" | "wav" | "ogg" | "aac" => Self::Audio,
            "vtt" | "srt" | "ass" | "lrc" => Self::Subtitle,
            "jpg" | "jpeg" | "png" | "webp" | "avif" => Self::Thumbnail,
            "json" => Self::Metadata,
            _ => Self::Other,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Artifact {
    pub id: ArtifactId,
    pub library_entry_id: LibraryEntryId,
    pub task_id: TaskId,
    pub root_id: OutputRootId,
    pub kind: ArtifactKind,
    pub relative_path: SafeRelativePath,
    pub size_bytes: u64,
    pub created_at: DateTime<Utc>,
}
