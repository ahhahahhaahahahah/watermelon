//! Error classification for yt-dlp stderr.
//!
//! Classification is deliberately conservative: an unknown failure stays
//! unknown and keeps its log tail instead of being mapped to a wrong retry
//! policy.

use watermelon_domain::EngineErrorKind;
use watermelon_engine_api::EngineError;

const MAX_DETAIL_CHARS: usize = 4000;

/// Removes credentials from a diagnostic line.
///
/// yt-dlp echoes request details on failure, including `Cookie` headers and
/// proxy URLs with user information. The classified message and the detail tail
/// both reach the UI and the log, so the sanitizer runs before either is built.
fn sanitize_line(line: &str) -> String {
    let trimmed = line.trim();
    if let Some((name, _)) = trimmed.split_once(':') {
        let normalized = name.trim().to_ascii_lowercase();
        if matches!(
            normalized.as_str(),
            "cookie" | "set-cookie" | "authorization" | "proxy-authorization"
        ) {
            return format!("{}: [redacted]", name.trim());
        }
    }
    redact_userinfo(trimmed)
}

fn redact_userinfo(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(scheme) = rest.find("://") {
        let after_scheme = scheme + 3;
        result.push_str(&rest[..after_scheme]);
        let tail = &rest[after_scheme..];
        match tail.find('@') {
            Some(at) if !tail[..at].contains('/') && !tail[..at].contains(char::is_whitespace) => {
                result.push_str("[redacted]");
                rest = &tail[at..];
            }
            _ => {
                rest = tail;
            }
        }
    }
    result.push_str(rest);
    result
}

fn sanitize(text: &str) -> String {
    text.lines()
        .map(sanitize_line)
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn classify(stderr: &str, exit_code: Option<i32>) -> EngineError {
    let stderr = &sanitize(stderr);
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
    } else if lowercase.contains("requested format is not available")
        || lowercase.contains("only images are available")
        || lowercase.contains("no video formats found")
    {
        EngineErrorKind::FormatsUnavailable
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

    // The raw line says which format was rejected, which is useless to a user.
    // The cause is either a sign-in wall or a missing challenge solver, so the
    // message states both possibilities while the stderr tail keeps the detail.
    let message = if kind == EngineErrorKind::FormatsUnavailable {
        "no downloadable formats were found; the item may require sign-in or a supported JavaScript challenge solver"
            .to_string()
    } else {
        stderr
            .lines()
            .rev()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or("yt-dlp failed")
            .to_string()
    };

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cookie_header_never_reaches_the_message_or_the_detail() {
        let error = classify("Cookie: session=secret\nERROR: boom", Some(1));
        assert!(!error.info.message.contains("secret"));
        assert!(!error
            .info
            .detail
            .clone()
            .unwrap_or_default()
            .contains("secret"));
    }

    #[test]
    fn credentials_in_a_url_are_redacted() {
        let error = classify("proxy https://user:secret@example.com failed", Some(1));
        let detail = error.info.detail.clone().unwrap_or_default();
        assert!(!detail.contains("secret"));
        assert!(detail.contains("[redacted]"));
    }

    #[test]
    fn rate_limits_are_classified() {
        let error = classify("HTTP Error 429: Too Many Requests", Some(1));
        assert_eq!(error.kind(), EngineErrorKind::RateLimited);
    }

    #[test]
    fn an_unknown_failure_stays_unknown() {
        let error = classify("something unexpected happened", Some(1));
        assert_eq!(error.kind(), EngineErrorKind::Unknown);
    }
}
