//! JSONL logging with rotation and redaction.
//!
//! Logs are files, not database rows. A chatty engine can write megabytes
//! without touching the primary store. Values that look like credentials are
//! redacted before a line reaches disk.

use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use async_trait::async_trait;
use chrono::Utc;
use serde_json::json;
use watermelon_ports::{LogEntry, LogError, Logger};

const MAX_FILE_BYTES: u64 = 10 * 1024 * 1024;
const MAX_FILES: usize = 5;
const MAX_MESSAGE_CHARS: usize = 16_000;

struct State {
    file: File,
    size: u64,
}

pub struct JsonlLogger {
    directory: PathBuf,
    state: Mutex<State>,
}

impl JsonlLogger {
    pub fn new(directory: PathBuf) -> std::io::Result<Self> {
        std::fs::create_dir_all(&directory)?;
        let path = directory.join("watermelon-0.jsonl");
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        let size = file.metadata().map(|metadata| metadata.len()).unwrap_or(0);
        Ok(Self {
            directory,
            state: Mutex::new(State { file, size }),
        })
    }

    fn rotate(state: &mut State, directory: &Path) -> std::io::Result<()> {
        // Keep files 0..MAX_FILES-1. Shifting the oldest into the last slot
        // would create one file more than `tail` reads.
        for index in (1..(MAX_FILES - 1)).rev() {
            let from = directory.join(format!("watermelon-{index}.jsonl"));
            let to = directory.join(format!("watermelon-{}.jsonl", index + 1));
            if from.exists() {
                let _ = std::fs::rename(&from, &to);
            }
        }
        let previous = directory.join("watermelon-0.jsonl");
        let archived = directory.join("watermelon-1.jsonl");
        if previous.exists() {
            let _ = std::fs::rename(&previous, &archived);
        }
        let path = directory.join("watermelon-0.jsonl");
        state.file = OpenOptions::new().create(true).append(true).open(&path)?;
        state.size = 0;
        Ok(())
    }
}

/// Replaces credentials embedded in a URL with a fixed marker.
///
/// A proxy URL such as `socks5://user:secret@host:1080` carries a password in
/// the user information section. It must never reach a log file, even when the
/// surrounding line contains no credential marker.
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

/// Redacts credential values while keeping the surrounding diagnostic text.
///
/// A marker alone is not a secret: an error such as `cookies file is invalid`
/// must stay readable. Only a marker followed by `:` or `=` starts a value, and
/// that value is replaced up to the end of the line.
fn redact(text: &str) -> String {
    text.split('\n')
        .map(|line| redact_line(&redact_userinfo(line)))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Redacts credential values in one line.
///
/// Every marker whose value starts after `:` or `=` is replaced up to the end
/// of the line. Replacing only the first match would leak a second credential
/// on the same diagnostic line.
fn redact_line(line: &str) -> String {
    let markers = [
        "cookie",
        "authorization",
        "password",
        "passwd",
        "token",
        "secret",
        "api_key",
        "apikey",
    ];
    let lower = line.to_ascii_lowercase();
    let mut best: Option<(usize, usize)> = None;
    for marker in markers {
        let mut from = 0usize;
        while let Some(relative) = lower[from..].find(marker) {
            let position = from + relative;
            let boundary = position == 0 || !line.as_bytes()[position - 1].is_ascii_alphanumeric();
            if boundary {
                let after = position + marker.len();
                let rest = &line[after..];
                let trimmed = rest.trim_start();
                if let Some(first) = trimmed.chars().next() {
                    if first == ':' || first == '=' {
                        let separator = after + (rest.len() - trimmed.len());
                        if best.map(|(current, _)| position < current).unwrap_or(true) {
                            best = Some((position, separator));
                        }
                        break;
                    }
                }
            }
            from = position + marker.len();
            if from >= lower.len() {
                break;
            }
        }
    }
    let Some((_, separator)) = best else {
        return line.to_string();
    };
    let mut output = String::with_capacity(line.len() + 16);
    output.push_str(&line[..=separator]);
    output.push_str(" [redacted]");
    output
}

fn truncate(text: &str) -> String {
    if text.chars().count() > MAX_MESSAGE_CHARS {
        let mut value: String = text.chars().take(MAX_MESSAGE_CHARS).collect();
        value.push_str("...");
        value
    } else {
        text.to_string()
    }
}

#[async_trait]
impl Logger for JsonlLogger {
    fn log(&self, entry: LogEntry) {
        let line = json!({
            "timestamp": Utc::now().to_rfc3339(),
            "level": entry.level.as_str(),
            "target": entry.target,
            "message": redact(&truncate(&entry.message)),
            "fields": entry
                .fields
                .iter()
                .map(|(key, value)| (key.clone(), redact(value)))
                .collect::<BTreeMap<String, String>>(),
        })
        .to_string();

        let Ok(mut state) = self.state.lock() else {
            return;
        };
        if state.size > MAX_FILE_BYTES && Self::rotate(&mut state, &self.directory).is_err() {
            return;
        }
        if writeln!(state.file, "{line}").is_ok() {
            state.size += line.len() as u64 + 1;
            let _ = state.file.flush();
        }
    }

    async fn tail(&self, lines: usize) -> Result<Vec<String>, LogError> {
        let mut files: Vec<PathBuf> = Vec::new();
        for index in 0..MAX_FILES {
            let path = self.directory.join(format!("watermelon-{index}.jsonl"));
            if path.exists() {
                files.push(path);
            }
        }
        // File 0 is the newest. Reading from the newest file first is what makes
        // the limit apply to the newest lines instead of the oldest ones.
        files.sort();

        let mut collected: Vec<String> = Vec::new();
        for path in files {
            let file = File::open(&path).map_err(|error| LogError::Backend(error.to_string()))?;
            let reader = BufReader::new(file);
            let mut file_lines: Vec<String> = Vec::new();
            for line in reader.lines() {
                match line {
                    Ok(value) => file_lines.push(value),
                    Err(error) => return Err(LogError::Backend(error.to_string())),
                }
            }
            file_lines.reverse();
            collected.extend(file_lines);
            if collected.len() >= lines {
                break;
            }
        }
        collected.truncate(lines);
        collected.reverse();
        Ok(collected)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use watermelon_ports::{LogEntry, LogLevel};

    fn temp_dir() -> PathBuf {
        let path = std::env::temp_dir().join(format!("watermelon-logs-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&path).expect("temp dir");
        path
    }

    #[tokio::test]
    async fn the_tail_is_taken_from_the_newest_file() {
        let dir = temp_dir();
        std::fs::write(dir.join("watermelon-2.jsonl"), "older-1\n").expect("older");
        std::fs::write(dir.join("watermelon-1.jsonl"), "old-1\nold-2\n").expect("old");
        let logger = JsonlLogger::new(dir.clone()).expect("logger");
        logger.log(LogEntry::new(LogLevel::Info, "test", "new-1"));
        logger.log(LogEntry::new(LogLevel::Info, "test", "new-2"));

        let lines = logger.tail(3).await.expect("tail");
        assert_eq!(lines.len(), 3);
        assert!(lines[0].contains("old-2"));
        assert!(lines[1].contains("new-1"));
        assert!(lines[2].contains("new-2"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_password_value_is_redacted_before_it_reaches_disk() {
        let dir = temp_dir();
        let logger = JsonlLogger::new(dir.clone()).expect("logger");
        logger.log(LogEntry::new(
            LogLevel::Warn,
            "test",
            "request failed password: hunter2",
        ));
        let contents = std::fs::read_to_string(dir.join("watermelon-0.jsonl")).expect("read");
        assert!(!contents.contains("hunter2"));
        assert!(contents.contains("[redacted]"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
