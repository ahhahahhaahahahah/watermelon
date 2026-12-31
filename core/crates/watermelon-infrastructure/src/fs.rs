//! Filesystem implementation.
//!
//! Absolute paths are prefixed with the extended-length marker so paths longer
//! than the classic Windows limit work without a separate code path. Symlinks
//! are skipped during scans so a downloaded tree cannot escape the root.

use std::path::{Path, PathBuf};

use async_trait::async_trait;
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

        // The finalizer picks the primary artifact from this order. A stable
        // order makes the choice deterministic instead of dependent on the
        // directory enumeration order.
        result.sort_by(|left, right| left.path.cmp(&right.path));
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
        let temporary = match path.file_name() {
            Some(name) => {
                let mut name = name.to_os_string();
                name.push(".tmp");
                path.with_file_name(name)
            }
            None => path.with_extension("tmp"),
        };
        tokio::fs::write(extended(&temporary), bytes)
            .await
            .map_err(|error| io_error(&temporary, error))?;
        // Rename replaces the target on Windows and on Unix. Removing it first
        // would leave a window in which the file does not exist at all.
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
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir() -> PathBuf {
        let path = std::env::temp_dir().join(format!("watermelon-fs-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&path).expect("temp dir");
        path
    }

    #[tokio::test]
    async fn writing_a_file_replaces_its_contents() {
        let dir = temp_dir();
        let path = dir.join("note.txt");
        let fs = StdFileSystem;
        fs.write_bytes(&path, b"one").await.expect("first write");
        fs.write_bytes(&path, b"two").await.expect("second write");
        assert_eq!(std::fs::read_to_string(&path).expect("read"), "two");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn listing_files_is_sorted_and_skips_directories() {
        let dir = temp_dir();
        std::fs::create_dir_all(dir.join("sub")).expect("sub");
        std::fs::write(dir.join("b.txt"), b"b").expect("b");
        std::fs::write(dir.join("a.txt"), b"a").expect("a");
        std::fs::write(dir.join("sub").join("c.txt"), b"c").expect("c");
        let files = StdFileSystem.list_files(&dir).await.expect("list");
        let names: Vec<String> = files
            .iter()
            .map(|entry| {
                entry
                    .path
                    .strip_prefix(&dir)
                    .expect("relative")
                    .to_string_lossy()
                    .to_string()
            })
            .collect();
        assert_eq!(names, vec!["a.txt", "b.txt", "sub\\c.txt"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
