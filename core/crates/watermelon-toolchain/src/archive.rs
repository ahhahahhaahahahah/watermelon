//! Safe archive extraction.
//!
//! Entry names are validated before extraction. Absolute paths, parent
//! traversal, symlinks and hardlinks are rejected. Uncompressed size is capped
//! so a malicious archive cannot fill the disk. Both formats share the same
//! path rules and the same size accounting.

use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

use flate2::read::GzDecoder;
use thiserror::Error;

const MAX_ENTRIES: usize = 200_000;
const MAX_TOTAL_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const COPY_BUFFER: usize = 64 * 1024;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_absolute_entry_is_rejected() {
        assert!(safe_relative(r"C:\Windows\system32").is_err());
        assert!(safe_relative("/etc/passwd").is_err());
    }

    #[test]
    fn a_parent_traversal_entry_is_rejected() {
        assert!(safe_relative("../evil").is_err());
        assert!(safe_relative("a/../../evil").is_err());
    }

    #[test]
    fn a_plain_entry_is_accepted() {
        assert_eq!(
            safe_relative("python-3.13/python.exe").expect("path"),
            PathBuf::from("python-3.13").join("python.exe")
        );
    }
}

#[derive(Debug, Error)]
pub enum ArchiveError {
    #[error("archive entry has an unsafe path: {0}")]
    UnsafePath(String),
    #[error("archive has too many entries")]
    TooManyEntries,
    #[error("archive expands beyond the allowed size")]
    TooLarge,
    #[error("archive error: {0}")]
    Archive(String),
    #[error("io error: {0}")]
    Io(String),
}

fn safe_relative(name: &str) -> Result<PathBuf, ArchiveError> {
    let normalized = name.replace('\\', "/");
    let path = Path::new(&normalized);
    let mut result = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(value) => {
                let value = value.to_string_lossy();
                if value.is_empty() || value == "." || value == ".." {
                    return Err(ArchiveError::UnsafePath(name.to_string()));
                }
                result.push(value.to_string());
            }
            Component::CurDir => {}
            _ => return Err(ArchiveError::UnsafePath(name.to_string())),
        }
    }
    if result.as_os_str().is_empty() {
        return Err(ArchiveError::UnsafePath(name.to_string()));
    }
    Ok(result)
}

/// Removes the leading directory that the archive wraps its payload in.
///
/// Component archives are repacked by the publisher with a stable root, so the
/// installer strips exactly that root. Entries outside it are ignored.
fn strip_prefix_root(relative: PathBuf, prefix: Option<&str>) -> Option<PathBuf> {
    let Some(prefix) = prefix else {
        return Some(relative);
    };
    let text = relative.to_string_lossy().replace('\\', "/");
    let rest = text.strip_prefix(prefix)?;
    let rest = rest.trim_start_matches('/');
    if rest.is_empty() {
        return None;
    }
    safe_relative(rest).ok()
}

fn write_entry<R: Read>(mut reader: R, target: &Path, limit: u64) -> Result<u64, ArchiveError> {
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|error| ArchiveError::Io(error.to_string()))?;
    }
    let mut output =
        std::fs::File::create(target).map_err(|error| ArchiveError::Io(error.to_string()))?;
    let mut buffer = [0u8; COPY_BUFFER];
    let mut written: u64 = 0;
    loop {
        let read = reader
            .read(&mut buffer)
            .map_err(|error| ArchiveError::Io(error.to_string()))?;
        if read == 0 {
            break;
        }
        // The limit is checked against the bytes actually produced, not the
        // size a header declares. A malformed archive cannot fill the disk by
        // lying about an entry size.
        if written.saturating_add(read as u64) > limit {
            return Err(ArchiveError::TooLarge);
        }
        output
            .write_all(&buffer[..read])
            .map_err(|error| ArchiveError::Io(error.to_string()))?;
        written += read as u64;
    }
    Ok(written)
}

/// Extracts a zip archive into `destination`, optionally stripping a prefix.
pub fn extract_zip(
    archive: &Path,
    destination: &Path,
    strip_root: Option<&str>,
) -> Result<(), ArchiveError> {
    let file = std::fs::File::open(archive).map_err(|error| ArchiveError::Io(error.to_string()))?;
    let mut zip =
        zip::ZipArchive::new(file).map_err(|error| ArchiveError::Archive(error.to_string()))?;

    if zip.len() > MAX_ENTRIES {
        return Err(ArchiveError::TooManyEntries);
    }

    let mut total: u64 = 0;

    for index in 0..zip.len() {
        let mut entry = zip
            .by_index(index)
            .map_err(|error| ArchiveError::Archive(error.to_string()))?;
        let name = entry.name().to_string();

        if entry.is_dir() {
            continue;
        }
        if entry
            .unix_mode()
            .map(|mode| mode & 0o170000 == 0o120000)
            .unwrap_or(false)
        {
            return Err(ArchiveError::UnsafePath(name));
        }

        let relative = safe_relative(&name)?;
        let Some(final_relative) = strip_prefix_root(relative, strip_root) else {
            continue;
        };

        let target = destination.join(&final_relative);
        let written = write_entry(&mut entry, &target, MAX_TOTAL_BYTES - total)?;
        total = total.saturating_add(written);
    }

    Ok(())
}

/// Extracts a gzip compressed tar archive into `destination`, optionally
/// stripping a prefix. Directories, symlinks and hardlinks are not materialized:
/// a directory is skipped and every other special entry is rejected.
pub fn extract_tar_gz(
    archive: &Path,
    destination: &Path,
    strip_root: Option<&str>,
) -> Result<(), ArchiveError> {
    let file = std::fs::File::open(archive).map_err(|error| ArchiveError::Io(error.to_string()))?;
    let decoder = GzDecoder::new(file);
    let mut tar = tar::Archive::new(decoder);
    let entries = tar
        .entries()
        .map_err(|error| ArchiveError::Archive(error.to_string()))?;

    let mut total: u64 = 0;
    let mut count: usize = 0;

    for entry in entries {
        let mut entry = entry.map_err(|error| ArchiveError::Archive(error.to_string()))?;
        count += 1;
        if count > MAX_ENTRIES {
            return Err(ArchiveError::TooManyEntries);
        }

        let entry_type = entry.header().entry_type();
        if entry_type.is_dir() {
            continue;
        }

        let name = entry
            .path()
            .map_err(|error| ArchiveError::Archive(error.to_string()))?
            .to_string_lossy()
            .to_string();

        if !entry_type.is_file() {
            return Err(ArchiveError::UnsafePath(name));
        }

        let relative = safe_relative(&name)?;
        let Some(final_relative) = strip_prefix_root(relative, strip_root) else {
            continue;
        };

        let target = destination.join(&final_relative);
        let written = write_entry(&mut entry, &target, MAX_TOTAL_BYTES - total)?;
        total = total.saturating_add(written);
    }

    Ok(())
}
