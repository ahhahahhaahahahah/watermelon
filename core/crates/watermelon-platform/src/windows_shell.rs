//! Shell implementation backed by the Windows API.

use std::path::Path;

use watermelon_ports::Shell;

use crate::{disk, shell};

pub struct WindowsShell;

impl Shell for WindowsShell {
    fn open(&self, path: &Path) -> Result<(), String> {
        shell::open_path(path).map_err(|error| error.to_string())
    }

    fn reveal(&self, path: &Path) -> Result<(), String> {
        shell::reveal_path(path).map_err(|error| error.to_string())
    }

    fn trash(&self, path: &Path) -> Result<(), String> {
        shell::trash_path(path).map_err(|error| error.to_string())
    }

    fn free_space(&self, path: &Path) -> Option<u64> {
        disk::disk_free_space(path)
    }
}
