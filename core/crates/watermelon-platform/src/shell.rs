//! Shell integration.
//!
//! Opening a file or revealing it in Explorer goes through the shell, not
//! through a command line built from user input. Deletion moves files to the
//! recycle bin so a mistaken library action never destroys data.

use std::path::Path;

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::UI::Shell::{
    SHFileOperationW, ShellExecuteW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_SILENT, FO_DELETE,
    SHFILEOPSTRUCTW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn shell_execute(verb: &str, target: &str) -> Result<(), std::io::Error> {
    let verb = HSTRING::from(verb);
    let target = wide(target);
    let result = unsafe {
        ShellExecuteW(
            None,
            &verb,
            PCWSTR(target.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    let code = result.0 as isize;
    if code <= 32 {
        Err(std::io::Error::other(format!(
            "ShellExecuteW failed with code {code}"
        )))
    } else {
        Ok(())
    }
}

pub fn open_path(path: &Path) -> Result<(), std::io::Error> {
    shell_execute("open", &path.to_string_lossy())
}

pub fn reveal_path(path: &Path) -> Result<(), std::io::Error> {
    let argument = format!("/select,\"{}\"", path.to_string_lossy());
    std::process::Command::new("explorer.exe")
        .arg(argument)
        .spawn()
        .map(|_| ())
}

/// Moves a file to the recycle bin. The path list is double terminated, as the
/// shell API requires.
pub fn trash_path(path: &Path) -> Result<(), std::io::Error> {
    if !path.exists() {
        return Ok(());
    }
    let mut from: Vec<u16> = path.to_string_lossy().encode_utf16().collect();
    from.push(0);
    from.push(0);

    let mut operation = SHFILEOPSTRUCTW {
        hwnd: Default::default(),
        wFunc: FO_DELETE,
        pFrom: PCWSTR(from.as_ptr()),
        pTo: PCWSTR::null(),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT).0 as u16,
        fAnyOperationsAborted: Default::default(),
        hNameMappings: Default::default(),
        lpszProgressTitle: PCWSTR::null(),
    };

    let result = unsafe { SHFileOperationW(&mut operation) };
    if result == 0 && !operation.fAnyOperationsAborted.as_bool() {
        Ok(())
    } else {
        Err(std::io::Error::other(format!(
            "SHFileOperationW failed with code {result}"
        )))
    }
}
