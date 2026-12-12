//! Filesystem port.
//!
//! All file access in the core goes through this trait. Path safety is enforced
//! by the domain before a path reaches this layer.

use std::path::{Path, PathBuf};

use async_trait::async_trait;
use thiserror::Error;

#[derive(Debug, Clone)]
pub struct FileEntry {
    pub path: PathBuf,
    pub size: u64,
}

#[derive(Debug, Clone, Error)]
pub enum FsError {
    #[error("filesystem error at {path}: {message}")]
    Io { path: String, message: String },
    #[error("path is outside the allowed root: {path}")]
    OutsideRoot { path: String },
    #[error("file is larger than the allowed limit: {path}")]
    TooLarge { path: String },
}

#[async_trait]
pub trait FileSystem: Send + Sync {
    async fn create_dir_all(&self, path: &Path) -> Result<(), FsError>;
    async fn list_files(&self, root: &Path) -> Result<Vec<FileEntry>, FsError>;
    async fn read_to_string(&self, path: &Path, max_bytes: u64) -> Result<String, FsError>;
    async fn read_bytes(&self, path: &Path, max_bytes: u64) -> Result<Vec<u8>, FsError>;
    async fn write_bytes(&self, path: &Path, bytes: &[u8]) -> Result<(), FsError>;
    async fn rename(&self, from: &Path, to: &Path) -> Result<(), FsError>;
    async fn copy(&self, from: &Path, to: &Path) -> Result<(), FsError>;
    async fn remove_dir_all(&self, path: &Path) -> Result<(), FsError>;
    async fn remove_file(&self, path: &Path) -> Result<(), FsError>;
    async fn exists(&self, path: &Path) -> bool;
    async fn is_dir(&self, path: &Path) -> bool;
    async fn file_size(&self, path: &Path) -> Result<u64, FsError>;
    async fn modified_at(
        &self,
        path: &Path,
    ) -> Result<Option<chrono::DateTime<chrono::Utc>>, FsError>;
}
