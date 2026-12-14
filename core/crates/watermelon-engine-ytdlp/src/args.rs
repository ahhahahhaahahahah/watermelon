//! Argument construction for yt-dlp.
//!
//! Every builder receives the resolved engine context, so proxy, cookie and
//! impersonation options are applied in one place and cannot be forgotten by a
//! caller. The final positional argument is always the source target: a URL or
//! a `ytsearch` expression.

use watermelon_domain::{AudioFormat, Container, DownloadOptions, JobSource, SponsorBlockMode};
use watermelon_engine_api::{DownloadRequest, EngineContext, ProbeRequest};

/// Prefix used by the progress template. A unique prefix means a progress line
/// can never be confused with a regular log line.
pub const PROGRESS_PREFIX: &str = "WM_PROGRESS|";

/// Builds the yt-dlp format expression.
///
/// A concrete height is a ceiling: every item of a selection is guaranteed to
/// offer a stream at or below it, so one choice can never fail for an item of a
/// mixed selection. A source that offers nothing below the ceiling still
/// downloads its best stream instead of failing, which is what a quick download
/// means by "this height, or the best the source offers".
fn format_selector(options: &DownloadOptions) -> String {
    if let Some(format_id) = &options.format_id {
        return format_id.clone();
    }
    if options.quality.is_audio() {
        return "bestaudio/b".to_string();
    }
    match options.quality.max_height() {
        Some(height) => format!("bv*[height<={height}]+ba/b[height<={height}]/bv*+ba/b"),
        None => "bv*+ba/b".to_string(),
    }
}

fn audio_format(format: AudioFormat) -> &'static str {
    format.as_str()
}

fn container_name(container: Container) -> &'static str {
    container.as_str()
}

/// Turns a source into the target yt-dlp understands.
///
/// `ytsearchN:query` is the documented search form; keeping it in the adapter
/// means the core and the UI never construct engine-specific syntax.
fn source_target(source: &JobSource) -> String {
    match source {
        JobSource::Url { url } => url.clone(),
        JobSource::Search { query, limit } => format!("ytsearch{limit}:{query}"),
    }
}

/// Arguments shared by every invocation.
///
/// The global user configuration is ignored and the cache is disabled so a job
/// is reproducible. Network options are applied here because they are global
/// for the process: a proxy password must never appear in the argument list,
/// where other processes can read it.
pub fn base_args(context: &EngineContext) -> Vec<String> {
    let paths = &context.paths;
    let mut args = vec![
        "-m".to_string(),
        "yt_dlp".to_string(),
        "--ignore-config".to_string(),
        "--no-color".to_string(),
        "--no-cache-dir".to_string(),
        "--no-mtime".to_string(),
        "--no-write-playlist-metafiles".to_string(),
        "--socket-timeout".to_string(),
        "30".to_string(),
        "--ffmpeg-location".to_string(),
        paths.ffmpeg_dir.to_string_lossy().to_string(),
    ];
    // YouTube serves video streams only after its JavaScript challenge is
    // solved. The solver ships inside the toolchain as `yt-dlp-ejs` and runs on
    // the bundled Deno; remote components are refused so a job never downloads
    // executable code at runtime.
    args.push("--js-runtimes".to_string());
    args.push("deno".to_string());
    args.push("--no-remote-components".to_string());
    if let Some(target) = &context.network.impersonate {
        args.push("--impersonate".to_string());
        args.push(target.clone());
    }
    if let Some(cookies) = &context.cookies {
        args.push("--cookies".to_string());
        args.push(cookies.path().to_string_lossy().to_string());
    }
    args
}

/// Item limit a probe receives from its source.
///
/// Only a search carries a limit, because the limit is part of the query
/// expression. A URL probe resolves the whole source.
fn stream_limit(request: &ProbeRequest) -> Option<u32> {
    match &request.source {
        JobSource::Url { .. } => None,
        JobSource::Search { limit, .. } => Some(*limit),
    }
}

/// Builds probe arguments. A single JSON document describes the container and
/// its first entry; streaming probe uses one JSON line per entry.
pub fn probe_container_args(context: &EngineContext, request: &ProbeRequest) -> Vec<String> {
    let mut args = base_args(context);
    args.push("--dump-single-json".to_string());
    args.push("--flat-playlist".to_string());
    args.push("--playlist-end".to_string());
    args.push("1".to_string());
    args.push("--skip-download".to_string());
    args.push(source_target(&request.source));
    args
}

pub fn probe_stream_args(context: &EngineContext, request: &ProbeRequest) -> Vec<String> {
    let mut args = base_args(context);
    args.push("--dump-json".to_string());
    args.push("--flat-playlist".to_string());
    args.push("--skip-download".to_string());
    if let Some(limit) = stream_limit(request) {
        args.push("--playlist-end".to_string());
        args.push(limit.to_string());
    }
    args.push(source_target(&request.source));
    args
}

pub fn download_args(context: &EngineContext, request: &DownloadRequest) -> Vec<String> {
    let options = &request.options;
    let mut args = base_args(context);

    args.push("--newline".to_string());
    args.push("--progress".to_string());
    args.push("--progress-template".to_string());
    args.push(format!(
        "download:{PROGRESS_PREFIX}%(progress.status)s|%(progress.downloaded_bytes)s|%(progress.total_bytes)s|%(progress.total_bytes_estimate)s|%(progress.speed)s|%(progress.eta)s|%(progress.fragment_index)s|%(progress.fragment_count)s"
    ));
    args.push("--write-info-json".to_string());

    args.push("--paths".to_string());
    args.push(request.staging_dir.to_string_lossy().to_string());
    args.push("--output".to_string());
    args.push("%(id)s.%(ext)s".to_string());

    args.push("--retries".to_string());
    args.push(options.retries.to_string());
    args.push("--fragment-retries".to_string());
    args.push(options.retries.to_string());
    args.push("--concurrent-fragments".to_string());
    args.push(options.concurrent_fragments.to_string());

    args.push("--format".to_string());
    args.push(format_selector(options));

    if options.quality.is_audio() {
        args.push("--extract-audio".to_string());
        args.push("--audio-format".to_string());
        args.push(audio_format(options.audio_format).to_string());
        args.push("--audio-quality".to_string());
        args.push("0".to_string());
    }

    if let Some(container) = options.container {
        args.push("--merge-output-format".to_string());
        args.push(container_name(container).to_string());
    }

    if options.write_subs {
        args.push("--write-subs".to_string());
        args.push("--sub-langs".to_string());
        args.push(options.sub_languages.join(","));
        if options.embed_subs {
            args.push("--embed-subs".to_string());
        }
    }

    if options.write_thumbnail {
        args.push("--write-thumbnail".to_string());
    }
    if options.embed_thumbnail {
        args.push("--embed-thumbnail".to_string());
    }
    if options.embed_metadata {
        args.push("--embed-metadata".to_string());
    }
    if options.embed_chapters {
        args.push("--embed-chapters".to_string());
    }

    match options.sponsorblock {
        SponsorBlockMode::Disabled => {}
        SponsorBlockMode::Mark => {
            args.push("--sponsorblock-mark".to_string());
            args.push("default".to_string());
        }
        SponsorBlockMode::Remove => {
            // Only paid promotion is cut. Intros, outros and self promotion
            // change the structure of the media, so a download never removes
            // them unless the user asks for that category explicitly.
            args.push("--sponsorblock-remove".to_string());
            args.push("sponsor".to_string());
        }
    }

    if options.aria2c.enabled {
        args.push("--downloader".to_string());
        args.push("aria2c".to_string());
        args.push("--downloader-args".to_string());
        args.push(format!(
            "aria2c:-x {} -s {} -k {}M --file-allocation=none",
            options.aria2c.connections, options.aria2c.split, options.aria2c.min_split_size_mb
        ));
    }

    if let Some(rate) = options.rate_limit_kib {
        args.push("--limit-rate".to_string());
        args.push(format!("{rate}K"));
    }

    match (&request.playlist_url, request.playlist_index) {
        (Some(playlist_url), Some(index)) => {
            args.push("--playlist-items".to_string());
            args.push(index.to_string());
            args.push(playlist_url.clone());
        }
        _ => {
            args.push("--no-playlist".to_string());
            args.push(request.url.clone());
        }
    }

    args
}

#[cfg(test)]
mod tests {
    use super::*;
    use watermelon_domain::Quality;

    #[test]
    fn a_concrete_height_is_a_ceiling_with_a_fallback() {
        let options = DownloadOptions {
            quality: Quality::Height(720),
            ..DownloadOptions::default()
        };
        assert_eq!(
            format_selector(&options),
            "bv*[height<=720]+ba/b[height<=720]/bv*+ba/b"
        );
    }

    #[test]
    fn audio_asks_for_the_best_audio_stream() {
        let options = DownloadOptions {
            quality: Quality::Audio,
            ..DownloadOptions::default()
        };
        assert_eq!(format_selector(&options), "bestaudio/b");
    }

    #[test]
    fn the_best_quality_asks_for_video_and_audio() {
        assert_eq!(format_selector(&DownloadOptions::default()), "bv*+ba/b");
    }

    #[test]
    fn a_search_becomes_a_ytsearch_expression() {
        let source = JobSource::Search {
            query: "cats".to_string(),
            limit: 5,
        };
        assert_eq!(source_target(&source), "ytsearch5:cats");
    }
}
