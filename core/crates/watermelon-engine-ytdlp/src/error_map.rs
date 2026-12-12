//! Error classification for yt-dlp stderr.
//!
//! Classification is deliberately conservative: an unknown failure stays
//! unknown and keeps its log tail instead of being mapped to a wrong retry
//! policy.

use watermelon_domain::EngineErrorKind;
use watermelon_engine_api::EngineError;

const MAX_DETAIL_CHARS: usize = 4000;

pub fn classify(stderr: &str, exit_code: Option<i32>) -> EngineError {
    let lowercase = stderr.to_ascii_lowercase();

    let kind = if lowercase.contains("http error 429") || lowercase.contains("too many requests") {
        EngineErrorKind::RateLimited
    } else if lowercase.contains("sign in to confirm")
        || lowercase.contains("login required")
        || lowercase.contains("private video")
        || lowercase.contains("members-only")
        || lowercase.contains("authentication")
    {
        EngineErrorKind::Authentication
    } else if lowercase.contains("cookies") {
        EngineErrorKind::Cookies
    } else if lowercase.contains("unsupported url") {
        EngineErrorKind::UnsupportedUrl
    } else if lowercase.contains("no space left")
        || lowercase.contains("disk full")
        || lowercase.contains("not enough space")
    {
        EngineErrorKind::DiskFull
    } else if lowercase.contains("ffmpeg")
        || lowercase.contains("postprocessing")
        || lowercase.contains("post-processing")
    {
        EngineErrorKind::Postprocessing
    } else if lowercase.contains("not available in your country")
        || lowercase.contains("geo restricted")
        || lowercase.contains("geo-restricted")
    {
        EngineErrorKind::GeoBlocked
    } else if lowercase.contains("is live")
        || lowercase.contains("live event")
        || lowercase.contains("live stream")
    {
        EngineErrorKind::LiveUnsupported
    } else if lowercase.contains("timed out")
        || lowercase.contains("timeout")
        || lowercase.contains("connection reset")
        || lowercase.contains("connection refused")
        || lowercase.contains("temporary failure")
        || lowercase.contains("network is unreachable")
        || lowercase.contains("http error 5")
    {
        EngineErrorKind::Network
    } else if lowercase.contains("video unavailable")
        || lowercase.contains("this video is unavailable")
        || lowercase.contains("http error 404")
        || lowercase.contains("does not exist")
    {
        EngineErrorKind::Unavailable
    } else if lowercase.contains("unable to open")
        || lowercase.contains("invalid path")
        || lowercase.contains("filename too long")
    {
        EngineErrorKind::PathInvalid
    } else if lowercase.contains("no such file")
        || lowercase.contains("not found")
        || lowercase.contains("cannot find")
    {
        EngineErrorKind::ProcessMissing
    } else {
        EngineErrorKind::Unknown
    };

    let message = stderr
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("yt-dlp failed")
        .to_string();

    let detail = if stderr.chars().count() > MAX_DETAIL_CHARS {
        let skip = stderr.chars().count() - MAX_DETAIL_CHARS;
        stderr.chars().skip(skip).collect()
    } else {
        stderr.to_string()
    };

    EngineError::new(kind, message)
        .with_detail(detail)
        .with_exit_code(exit_code)
}
