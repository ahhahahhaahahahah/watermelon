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

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    use watermelon_domain::{DownloadOptions, JobId, TaskId};
    use watermelon_engine_api::EventSink;

    struct Recorder(Mutex<Vec<TaskProgress>>);

    impl EventSink for Recorder {
        fn emit(&self, event: EngineEvent) {
            if let EngineEvent::Progress(progress) = event {
                self.0.lock().expect("recorder").push(progress);
            }
        }
    }

    fn request() -> DownloadRequest {
        DownloadRequest {
            task_id: TaskId::new(),
            job_id: JobId::new(),
            url: "https://example.com/v".to_string(),
            playlist_url: None,
            playlist_index: None,
            item_index: 0,
            item_count: 1,
            title: "Example".to_string(),
            options: DownloadOptions::default(),
            staging_dir: PathBuf::new(),
            output_root: PathBuf::new(),
        }
    }

    #[test]
    fn a_progress_line_is_parsed() {
        let recorder = Arc::new(Recorder(Mutex::new(Vec::new())));
        let sink: SharedSink = recorder.clone();
        assert!(handle_line(
            "WM_PROGRESS|downloading|100|200|NA|50|10|1|2",
            &request(),
            &sink
        ));
        let progress = recorder.0.lock().expect("recorder");
        assert_eq!(progress.len(), 1);
        assert_eq!(progress[0].downloaded_bytes, Some(100));
        assert_eq!(progress[0].total_bytes, Some(200));
        assert_eq!(progress[0].speed_bytes_per_second, Some(50));
        assert_eq!(progress[0].eta_seconds, Some(10));
        assert_eq!(progress[0].phase, TransferPhase::Downloading);
    }

    #[test]
    fn a_finished_line_switches_to_postprocessing() {
        let recorder = Arc::new(Recorder(Mutex::new(Vec::new())));
        let sink: SharedSink = recorder.clone();
        assert!(handle_line(
            "WM_PROGRESS|finished|200|200|NA|0|0|2|2",
            &request(),
            &sink
        ));
        let progress = recorder.0.lock().expect("recorder");
        assert_eq!(progress[0].phase, TransferPhase::Postprocessing);
    }

    #[test]
    fn a_regular_output_line_is_ignored() {
        let recorder = Arc::new(Recorder(Mutex::new(Vec::new())));
        let sink: SharedSink = recorder.clone();
        assert!(!handle_line("[download] 12.3%", &request(), &sink));
        assert!(recorder.0.lock().expect("recorder").is_empty());
    }
}
