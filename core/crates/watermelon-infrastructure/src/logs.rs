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

/// Redacts the value of anything that looks like a credential.
fn redact(text: &str) -> String {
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
    if !markers.iter().any(|marker| lowercase.contains(marker)) {
        return text.to_string();
    }
    let split = text.find([':', '=']).or_else(|| text.find(' '));
    match split {
        Some(index) => format!("{} [redacted]", &text[..=index]),
        None => "[redacted]".to_string(),
    }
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
