//! Application data locations.
//!
//! Paths are resolved through Windows APIs, not through string constants, so a
//! relocated profile or a non-default Downloads folder works correctly.

use std::path::PathBuf;

use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{FOLDERID_Downloads, SHGetKnownFolderPath, KF_FLAG_DEFAULT};

pub fn local_app_data() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join("AppData").join("Local"))
}

pub fn home() -> PathBuf {
    if let Some(profile) = std::env::var_os("USERPROFILE") {
        return PathBuf::from(profile);
    }
    let drive = std::env::var("HOMEDRIVE").unwrap_or_default();
    let path = std::env::var("HOMEPATH").unwrap_or_default();
    PathBuf::from(format!("{drive}{path}"))
}

/// Root of all application data: database, logs, cache, managed toolchain.
pub fn data_dir() -> PathBuf {
    local_app_data().join("Watermelon")
}

/// Default output root. The Downloads known folder is the right place; the
/// Watermelon subfolder keeps the library separate from unrelated files.
pub fn default_output_root() -> PathBuf {
    downloads()
        .unwrap_or_else(|| home().join("Downloads"))
        .join("Watermelon")
}

fn downloads() -> Option<PathBuf> {
    unsafe {
        let path = SHGetKnownFolderPath(&FOLDERID_Downloads, KF_FLAG_DEFAULT, None).ok()?;
        let result = path.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(path.0 as *const core::ffi::c_void));
        result
    }
}
