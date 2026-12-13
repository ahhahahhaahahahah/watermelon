//! Installer lock.
//!
//! A silent update replaces the application binaries while the user may still
//! start the application. The installer holds `update-install.lock` in the
//! application directory for the whole replacement. A process started from
//! those binaries reads the lock first and leaves, so it never keeps a file
//! busy that the installer has to overwrite.
//!
//! The lock is an exclusively opened file: the operating system releases it
//! when the installer exits, so a crash never blocks the next start. A lock
//! file left behind by a crash opens normally and does not block anything.

use std::fs::OpenOptions;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::ERROR_SHARING_VIOLATION;

/// Name of the lock the installer holds in the application directory.
pub const INSTALL_LOCK_FILE: &str = "update-install.lock";

/// Directory that holds the running executable.
///
/// The installer replaces exactly this directory, so the lock is looked up
/// here and not in the data directory: a relocated data directory must not
/// hide an installation that is replacing the binaries.
pub fn application_directory() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf))
}

/// Returns true while an installer replaces the files of `app_dir`.
///
/// The installer opens the lock without a share mode, so an attempt to open it
/// fails with a sharing violation for as long as its handle exists. A missing
/// file means no installation is running, and an openable file is a leftover
/// that no longer protects anything.
pub fn installer_running(app_dir: &Path) -> bool {
    let path = app_dir.join(INSTALL_LOCK_FILE);
    match OpenOptions::new().read(true).share_mode(0).open(&path) {
        Ok(_) => false,
        Err(error) => error.raw_os_error() == Some(ERROR_SHARING_VIOLATION.0 as i32),
    }
}
