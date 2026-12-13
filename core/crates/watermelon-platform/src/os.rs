//! Windows version reporting.
//!
//! `GetVersionEx` reports the compatibility-shimmed version unless the process
//! manifest opts into a newer Windows, and the manifest only declares Windows
//! 10. `RtlGetVersion` returns the real build, which is what diagnostics and the
//! system information page must show.

#[repr(C)]
struct OsVersionInfo {
    size: u32,
    major: u32,
    minor: u32,
    build: u32,
    platform: u32,
    service_pack: [u16; 128],
}

unsafe extern "system" {
    fn RtlGetVersion(info: *mut OsVersionInfo) -> i32;
}

/// Human readable operating system name and build.
pub fn version_string() -> String {
    let mut info = OsVersionInfo {
        size: std::mem::size_of::<OsVersionInfo>() as u32,
        major: 0,
        minor: 0,
        build: 0,
        platform: 0,
        service_pack: [0; 128],
    };
    // A non-zero status means the call failed; the fallback is still honest
    // about what is known instead of guessing a version.
    let status = unsafe { RtlGetVersion(&mut info) };
    if status != 0 {
        return "Windows".to_string();
    }
    let name = if info.major >= 10 && info.build >= 22000 {
        "Windows 11"
    } else if info.major >= 10 {
        "Windows 10"
    } else {
        "Windows"
    };
    format!("{name} {}.{} build {}", info.major, info.minor, info.build)
}
