//! Windows platform integration.
//!
//! Process execution, single-instance locking, sleep inhibition, autostart and
//! shell integration live here. The domain and application layers see ports.

pub mod cookie_file;
pub mod cookie_vault;
pub mod disk;
pub mod dpapi;
pub mod os;
pub mod power;
pub mod process;
pub mod shell;
pub mod single_instance;
pub mod windows_shell;

pub use cookie_file::TemporaryCookieFiles;
pub use cookie_vault::DpapiCookieVault;
pub use disk::disk_free_space;
pub use os::version_string;
pub use power::{allow_sleep, prevent_sleep};
pub use process::WindowsProcessRunner;
pub use shell::{open_path, reveal_path, trash_path};
pub use single_instance::InstanceLock;
pub use windows_shell::WindowsShell;
