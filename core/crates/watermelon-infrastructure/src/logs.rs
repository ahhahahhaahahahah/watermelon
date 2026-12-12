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
    path: PathBuf,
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
            state: Mutex::new(State { file, path, size }),
        })
    }

    fn rotate(state: &mut State, directory: &Path) -> std::io::Result<()> {
        for index in (1..MAX_FILES).rev() {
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
        state.path = path;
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
    let text = redact_userinfo(text);
    let lowercase = text.to_ascii_lowercase();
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
    for marker in markers {
        let Some(position) = lowercase.find(marker) else {
            continue;
        };
        let after_marker = position + marker.len();
        let rest = &text[after_marker..];
        let trimmed = rest.trim_start();
        if !trimmed.starts_with(':') && !trimmed.starts_with('=') {
            continue;
        }
        let Some(separator) = rest.find([':', '=']) else {
            continue;
        };
        let split = after_marker + separator;
        return format!("{} [redacted]", &text[..=split]);
    }
    text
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
        files.sort();
        files.reverse();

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
