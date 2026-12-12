//! Progress line parsing.
//!
//! The template emits numeric fields separated by `|`. Missing values are
//! reported by yt-dlp as `NA`, `None` or an empty token.

use chrono::Utc;
use watermelon_domain::{TaskProgress, TransferPhase};
use watermelon_engine_api::{DownloadRequest, EngineEvent, SharedSink};

use crate::args::PROGRESS_PREFIX;

fn number(token: &str) -> Option<u64> {
    let token = token.trim();
    if token.is_empty() || token == "NA" || token == "None" || token == "N/A" {
        return None;
    }
    let integer = token.split('.').next().unwrap_or(token);
    integer.parse::<u64>().ok()
}

/// Parses one progress line and emits an engine event. Returns true when the
/// line was a progress line.
pub fn handle_line(line: &str, request: &DownloadRequest, sink: &SharedSink) -> bool {
    let Some(payload) = line.strip_prefix(PROGRESS_PREFIX) else {
        return false;
    };
    let fields: Vec<&str> = payload.split('|').collect();
    if fields.len() < 8 {
        return false;
    }

    let status = fields[0].trim();
    let downloaded = number(fields[1]);
    let total = number(fields[2]);
    let total_estimate = number(fields[3]);
    let speed = number(fields[4]);
    let eta = number(fields[5]);

    let phase = match status {
        "finished" => TransferPhase::Postprocessing,
        _ => TransferPhase::Downloading,
    };

    let (total_bytes, is_estimate) = match total {
        Some(value) => (Some(value), false),
        None => (total_estimate, total_estimate.is_some()),
    };

    // A misbehaving extractor can report more downloaded bytes than the total.
    // The UI must not render negative progress, so the total is lifted to the
    // downloaded value and the inconsistency is left to the log.
    let total_bytes = match (downloaded, total_bytes) {
        (Some(downloaded), Some(total)) if downloaded > total => Some(downloaded),
        (_, total) => total,
    };

    let progress = TaskProgress {
        task_id: request.task_id,
        job_id: request.job_id,
        phase,
        item_index: request.item_index,
        item_count: request.item_count,
        downloaded_bytes: downloaded,
        total_bytes,
        total_is_estimate: is_estimate,
        speed_bytes_per_second: speed,
        eta_seconds: eta,
        message: None,
        updated_at: Utc::now(),
    };
    sink.emit(EngineEvent::Progress(progress));
    true
}
