//! Filesystem implementation.
//!
//! Absolute paths are prefixed with the extended-length marker so paths longer
//! than the classic Windows limit work without a separate code path. Symlinks
//! are skipped during scans so a downloaded tree cannot escape the root.

use std::path::{Path, PathBuf};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use watermelon_ports::{FileEntry, FileSystem, FsError};

pub struct StdFileSystem;

fn io_error(path: &Path, error: std::io::Error) -> FsError {
    FsError::Io {
        path: path.to_string_lossy().to_string(),
        message: error.to_string(),
    }
}

/// Converts an absolute path into a form that supports paths beyond MAX_PATH.
fn extended(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        let text = path.to_string_lossy();
        if text.starts_with(r"\\?\") {
            return path.to_path_buf();
        }
        if let Some(rest) = text.strip_prefix(r"\\") {
            return PathBuf::from(format!(r"\\?\UNC\{rest}"));
        }
        if path.is_absolute() {
            return PathBuf::from(format!(r"\\?\{text}"));
        }
    }
    path.to_path_buf()
}

fn plain(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{rest}"));
    }
    if let Some(rest) = text.strip_prefix(r"\\?\") {
        return PathBuf::from(rest.to_string());
    }
    path.to_path_buf()
}

#[async_trait]
impl FileSystem for StdFileSystem {
    async fn create_dir_all(&self, path: &Path) -> Result<(), FsError> {
        tokio::fs::create_dir_all(extended(path))
            .await
            .map_err(|error| io_error(path, error))
    }

    async fn list_files(&self, root: &Path) -> Result<Vec<FileEntry>, FsError> {
        let mut result = Vec::new();
        let mut stack = vec![root.to_path_buf()];

        while let Some(directory) = stack.pop() {
            let mut entries = tokio::fs::read_dir(extended(&directory))
                .await
                .map_err(|error| io_error(&directory, error))?;
            while let Some(entry) = entries
                .next_entry()
                .await
                .map_err(|error| io_error(&directory, error))?
            {
                let file_type = entry
                    .file_type()
                    .await
                    .map_err(|error| io_error(&entry.path(), error))?;
                if file_type.is_symlink() {
                    continue;
                }
                if file_type.is_dir() {
                    stack.push(plain(&entry.path()));
                    continue;
                }
                let metadata = entry
                    .metadata()
                    .await
                    .map_err(|error| io_error(&entry.path(), error))?;
                result.push(FileEntry {
                    path: plain(&entry.path()),
                    size: metadata.len(),
                });
            }
        }

        Ok(result)
    }

    async fn read_to_string(&self, path: &Path, max_bytes: u64) -> Result<String, FsError> {
        let bytes = self.read_bytes(path, max_bytes).await?;
        String::from_utf8(bytes).map_err(|error| FsError::Io {
            path: path.to_string_lossy().to_string(),
            message: error.to_string(),
        })
    }

    async fn read_bytes(&self, path: &Path, max_bytes: u64) -> Result<Vec<u8>, FsError> {
        let metadata = tokio::fs::metadata(extended(path))
            .await
            .map_err(|error| io_error(path, error))?;
        if metadata.len() > max_bytes {
            return Err(FsError::TooLarge {
                path: path.to_string_lossy().to_string(),
            });
        }
        tokio::fs::read(extended(path))
            .await
            .map_err(|error| io_error(path, error))
    }

    async fn write_bytes(&self, path: &Path, bytes: &[u8]) -> Result<(), FsError> {
        if let Some(parent) = path.parent() {
            self.create_dir_all(parent).await?;
        }
        let temporary = path.with_extension(format!(
            "{}.tmp",
            path.extension()
                .map(|value| value.to_string_lossy().to_string())
                .unwrap_or_else(|| "file".to_string())
        ));
        tokio::fs::write(extended(&temporary), bytes)
            .await
            .map_err(|error| io_error(&temporary, error))?;
        if tokio::fs::metadata(extended(path)).await.is_ok() {
            tokio::fs::remove_file(extended(path))
                .await
                .map_err(|error| io_error(path, error))?;
        }
        tokio::fs::rename(extended(&temporary), extended(path))
            .await
            .map_err(|error| io_error(path, error))
    }

    async fn rename(&self, from: &Path, to: &Path) -> Result<(), FsError> {
        if let Some(parent) = to.parent() {
            self.create_dir_all(parent).await?;
        }
        if tokio::fs::metadata(extended(to)).await.is_ok() {
            return Err(FsError::Io {
                path: to.to_string_lossy().to_string(),
                message: "target already exists".to_string(),
            });
        }
        tokio::fs::rename(extended(from), extended(to))
            .await
            .map_err(|error| io_error(from, error))
    }

    async fn copy(&self, from: &Path, to: &Path) -> Result<(), FsError> {
        if let Some(parent) = to.parent() {
            self.create_dir_all(parent).await?;
        }
        tokio::fs::copy(extended(from), extended(to))
            .await
            .map(|_| ())
            .map_err(|error| io_error(from, error))
    }

    async fn remove_dir_all(&self, path: &Path) -> Result<(), FsError> {
        tokio::fs::remove_dir_all(extended(path))
            .await
            .map_err(|error| io_error(path, error))
    }

    async fn remove_file(&self, path: &Path) -> Result<(), FsError> {
        tokio::fs::remove_file(extended(path))
            .await
            .map_err(|error| io_error(path, error))
    }

    async fn exists(&self, path: &Path) -> bool {
        tokio::fs::metadata(extended(path)).await.is_ok()
    }

    async fn is_dir(&self, path: &Path) -> bool {
        tokio::fs::metadata(extended(path))
            .await
            .map(|metadata| metadata.is_dir())
            .unwrap_or(false)
    }

    async fn file_size(&self, path: &Path) -> Result<u64, FsError> {
        tokio::fs::metadata(extended(path))
            .await
            .map(|metadata| metadata.len())
            .map_err(|error| io_error(path, error))
    }

    async fn modified_at(&self, path: &Path) -> Result<Option<DateTime<Utc>>, FsError> {
        let metadata = tokio::fs::metadata(extended(path))
            .await
            .map_err(|error| io_error(path, error))?;
        Ok(metadata.modified().ok().map(DateTime::<Utc>::from))
    }
}
