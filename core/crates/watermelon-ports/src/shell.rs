//! Shell and operating system integration port.
//!
//! The core never calls the Windows shell directly. Opening a file, revealing it
//! in the file manager, moving it to the recycle bin, querying free space and
//! managing autostart all go through this trait, so the core stays portable and
//! the platform crate owns the operating system specifics.

use std::path::Path;

pub trait Shell: Send + Sync {
    /// Opens a file or folder with the user's default handler.
    fn open(&self, path: &Path) -> Result<(), String>;

    /// Reveals a file in the file manager.
    fn reveal(&self, path: &Path) -> Result<(), String>;

    /// Moves a file to the recycle bin.
    fn trash(&self, path: &Path) -> Result<(), String>;

    /// Free bytes available on the volume that contains the path.
    fn free_space(&self, path: &Path) -> Option<u64>;
}
