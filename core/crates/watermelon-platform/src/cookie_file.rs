//! Temporary cookie files for engine processes.
//!
//! A cookie jar is materialized into a private file for the duration of one
//! engine call and removed when the returned guard is dropped. The operating
//! system `FILE_FLAG_DELETE_ON_CLOSE` is deliberately not used: a delete-pending
//! file can only be opened by a process that also passes `FILE_SHARE_DELETE`,
//! and yt-dlp's Python runtime does not. The file lives in the application data
//! directory, is readable only by the current user and is cleaned at startup
//! when a previous process crashed before the guard ran.

use std::path::PathBuf;
use std::sync::Arc;

use watermelon_ports::{CookieFile, CookieFileGuard, CookieFileLease, SecretError};

struct FileLease {
    path: PathBuf,
}

impl Drop for FileLease {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

impl CookieFileLease for FileLease {}

pub struct TemporaryCookieFiles {
    directory: PathBuf,
}

impl TemporaryCookieFiles {
    /// Creates the directory and removes files left by a previous crash.
    ///
    /// No engine runs during startup, so every `cookies-*.txt` file in the
    /// directory is an orphan.
    pub fn new(directory: PathBuf) -> Self {
        let _ = std::fs::create_dir_all(&directory);
        if let Ok(entries) = std::fs::read_dir(&directory) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                if name.to_string_lossy().starts_with("cookies-") {
                    let _ = std::fs::remove_file(entry.path());
                }
            }
        }
        Self { directory }
    }
}

impl CookieFileGuard for TemporaryCookieFiles {
    fn materialize(&self, plaintext: &str) -> Result<CookieFile, SecretError> {
        std::fs::create_dir_all(&self.directory)
            .map_err(|error| SecretError::Backend(error.to_string()))?;
        let path = self
            .directory
            .join(format!("cookies-{}.txt", unique_suffix()));
        std::fs::write(&path, plaintext)
            .map_err(|error| SecretError::Backend(error.to_string()))?;
        Ok(CookieFile::new(path.clone(), Arc::new(FileLease { path })))
    }
}

fn unique_suffix() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    format!("{nanos:x}")
}
