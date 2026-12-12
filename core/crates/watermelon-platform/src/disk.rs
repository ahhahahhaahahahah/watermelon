//! Disk space queries.

use std::path::Path;

use windows::core::PCWSTR;
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

/// Returns the free bytes available to the current user on the volume that
/// contains `path`. The path is reduced to its root because the API expects a
/// directory on the target volume.
pub fn disk_free_space(path: &Path) -> Option<u64> {
    let root = volume_root(path)?;
    let wide: Vec<u16> = root.encode_utf16().chain(std::iter::once(0)).collect();
    let mut available: u64 = 0;
    let result = unsafe {
        GetDiskFreeSpaceExW(
            PCWSTR(wide.as_ptr()),
            Some(&mut available as *mut u64),
            None,
            None,
        )
    };
    if result.is_ok() {
        Some(available)
    } else {
        None
    }
}

fn volume_root(path: &Path) -> Option<String> {
    let text = path.to_string_lossy();
    let bytes = text.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' {
        return Some(format!("{}:\\", &text[..1]));
    }
    if text.starts_with(r"\\") {
        let mut parts = text.splitn(4, '\\');
        let _ = parts.next();
        let server = parts.next()?;
        let share = parts.next()?;
        return Some(format!(r"\\{server}\{share}"));
    }
    None
}
