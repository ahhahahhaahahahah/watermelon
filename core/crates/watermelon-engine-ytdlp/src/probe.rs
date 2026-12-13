//! Probe output parsing.
//!
//! The container probe returns a single JSON document. The streaming probe
//! returns one JSON document per line, which keeps memory bounded for large
//! channels.

use serde_json::Value;
use watermelon_domain::MediaItem;

pub struct ParsedContainer {
    pub title: String,
    pub is_playlist: bool,
    pub total_hint: Option<u64>,
    pub first_entry: Option<Value>,
    pub single: Option<Value>,
}

pub fn parse_container(value: &Value, fallback_title: &str) -> ParsedContainer {
    let is_playlist = value
        .get("_type")
        .and_then(Value::as_str)
        .map(|kind| kind == "playlist" || kind == "multi_video")
        .unwrap_or_else(|| value.get("entries").is_some());

    let title = value
        .get("title")
        .and_then(Value::as_str)
        .filter(|title| !title.is_empty())
        .unwrap_or(fallback_title)
        .to_string();

    let total_hint = value
        .get("playlist_count")
        .and_then(Value::as_u64)
        .or_else(|| {
            value
                .get("entries")
                .and_then(Value::as_array)
                .map(|entries| entries.len() as u64)
        });

    if is_playlist {
        let first_entry = value
            .get("entries")
            .and_then(Value::as_array)
            .and_then(|entries| entries.first())
            .cloned();
        ParsedContainer {
            title,
            is_playlist,
            total_hint,
            first_entry,
            single: None,
        }
    } else {
        ParsedContainer {
            title,
            is_playlist,
            total_hint: Some(1),
            first_entry: None,
            single: Some(value.clone()),
        }
    }
}

/// Collects the video heights an item can actually be downloaded at.
///
/// yt-dlp lists storyboards and still images among the formats; they are not
/// video streams and must never become a quality choice. A flat playlist entry
/// carries no formats at all, so an empty result means "unknown".
fn video_heights(value: &Value) -> Vec<u32> {
    let mut heights = Vec::new();
    for key in ["formats", "requested_formats"] {
        let Some(formats) = value.get(key).and_then(Value::as_array) else {
            continue;
        };
        for format in formats {
            let vcodec = format
                .get("vcodec")
                .and_then(Value::as_str)
                .unwrap_or("none");
            if vcodec == "none" || vcodec == "images" {
                continue;
            }
            if format.get("ext").and_then(Value::as_str) == Some("mhtml") {
                continue;
            }
            let Some(height) = format.get("height").and_then(Value::as_u64) else {
                continue;
            };
            if height == 0 || height > u32::MAX as u64 {
                continue;
            }
            heights.push(height as u32);
        }
    }
    heights.sort_unstable();
    heights.dedup();
    heights.reverse();
    heights
}

/// Converts one yt-dlp entry into a manifest item.
pub fn parse_entry(
    value: &Value,
    index: u32,
    source_url: &str,
    already_downloaded: bool,
) -> Option<MediaItem> {
    let source_id = match value.get("id") {
        Some(Value::String(id)) => id.clone(),
        Some(Value::Number(id)) => id.to_string(),
        _ => return None,
    };

    let title = value
        .get("title")
        .and_then(Value::as_str)
        .filter(|title| !title.is_empty())
        .unwrap_or(&source_id)
        .to_string();

    let webpage_url = value
        .get("webpage_url")
        .and_then(Value::as_str)
        .filter(|url| url.starts_with("http"))
        .map(str::to_string);

    let raw_url = value
        .get("url")
        .and_then(Value::as_str)
        .filter(|url| url.starts_with("http"))
        .map(str::to_string);

    let playlist_index = value
        .get("playlist_index")
        .and_then(Value::as_u64)
        .map(|value| value as u32);

    let (url, playlist_url, playlist_index) = match (webpage_url, raw_url) {
        (Some(url), _) => (url, None, None),
        (None, Some(url)) => (url, None, None),
        (None, None) => {
            let index = playlist_index?;
            (String::new(), Some(source_url.to_string()), Some(index))
        }
    };

    let uploader = value
        .get("uploader")
        .and_then(Value::as_str)
        .or_else(|| value.get("channel").and_then(Value::as_str))
        .map(str::to_string);

    let duration_seconds = value
        .get("duration")
        .and_then(Value::as_f64)
        .filter(|duration| *duration >= 0.0)
        .map(|duration| duration.round() as u64);

    let thumbnail_url = value
        .get("thumbnails")
        .and_then(Value::as_array)
        .and_then(|thumbnails| thumbnails.last())
        .and_then(|thumbnail| thumbnail.get("url"))
        .and_then(Value::as_str)
        .or_else(|| value.get("thumbnail").and_then(Value::as_str))
        .map(str::to_string);

    Some(MediaItem {
        index,
        source_id,
        url,
        playlist_url,
        playlist_index,
        title,
        uploader,
        duration_seconds,
        thumbnail_url,
        already_downloaded,
        video_heights: video_heights(value),
    })
}
