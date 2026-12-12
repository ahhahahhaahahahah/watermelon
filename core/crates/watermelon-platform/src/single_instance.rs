//! Single instance lock.
//!
//! The lock is an exclusively opened file. The operating system releases it when
//! the process exits, so a crash never leaves a stale lock behind.

use std::fs::{File, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use std::path::Path;

use windows::Win32::Foundation::ERROR_SHARING_VIOLATION;

pub struct InstanceLock {
    _file: File,
}

impl InstanceLock {
    /// Returns `None` when another process already owns the lock.
    pub fn acquire(path: &Path) -> std::io::Result<Option<Self>> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let result = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .open(path);
        match result {
            Ok(file) => Ok(Some(Self { _file: file })),
            Err(error) if error.raw_os_error() == Some(ERROR_SHARING_VIOLATION.0 as i32) => {
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }
}
