//! Shell integration.
//!
//! Opening a file, revealing it in Explorer and moving it to the recycle bin go
//! through the shell item model, never through a command line assembled from a
//! path. The shell owns the window and the selection, so the application does
//! not have to parse or quote anything itself.

use std::path::Path;

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Shell::{
    ILCreateFromPathW, ILFree, SHFileOperationW, SHOpenFolderAndSelectItems, ShellExecuteW,
    FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_SILENT, FO_DELETE, SHFILEOPSTRUCTW,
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

/// Reveals a file or folder in the file manager.
///
/// The shell item API is used instead of `explorer.exe /select`. A process
/// launcher re-quotes an argument that contains spaces, and the shell then reads
/// the whole string as one path: the selection is lost and the home folder
/// opens instead. Building a shell item keeps any Unicode name and any space
/// intact, because nothing is parsed from a command line.
pub fn reveal_path(path: &Path) -> Result<(), std::io::Error> {
    let target = wide(&path.to_string_lossy());
    // The shell item API is apartment-threaded. A worker thread may already
    // belong to another apartment, in which case the call is attempted without
    // taking ownership of the initialization.
    let initialized = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
    let result = unsafe {
        let item = ILCreateFromPathW(PCWSTR(target.as_ptr()));
        if item.is_null() {
            Err(std::io::Error::other(
                "the shell could not resolve the download path",
            ))
        } else {
            let opened = SHOpenFolderAndSelectItems(item, None, 0);
            ILFree(Some(item as *const _));
            opened.map_err(|error| {
                std::io::Error::other(format!("the folder could not be opened: {error}"))
            })
        }
    };
    if initialized {
        unsafe { CoUninitialize() };
    }
    result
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
