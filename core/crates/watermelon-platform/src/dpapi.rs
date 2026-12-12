//! Data Protection API wrapper.
//!
//! Cookie contents are encrypted for the current Windows user. The blob can be
//! read only by the same user on the same machine, which is the correct scope
//! for a per-user download manager.

use windows::core::PCWSTR;
use windows::Win32::Foundation::{LocalFree, HLOCAL};
use windows::Win32::Security::Cryptography::{
    CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
};

fn input_blob(data: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB {
        cbData: data.len() as u32,
        pbData: data.as_ptr() as *mut u8,
    }
}

fn empty_blob() -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    }
}

/// Encrypts bytes for the current user.
pub fn protect(plaintext: &[u8]) -> Result<Vec<u8>, String> {
    let input = input_blob(plaintext);
    let mut output = empty_blob();
    unsafe {
        CryptProtectData(
            &input,
            PCWSTR::null(),
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
        .map_err(|error| error.to_string())?;
        let bytes = take_blob(&mut output);
        Ok(bytes)
    }
}

/// Decrypts bytes produced by [`protect`] for the current user.
pub fn unprotect(ciphertext: &[u8]) -> Result<Vec<u8>, String> {
    let input = input_blob(ciphertext);
    let mut output = empty_blob();
    unsafe {
        CryptUnprotectData(
            &input,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
        .map_err(|error| error.to_string())?;
        let bytes = take_blob(&mut output);
        Ok(bytes)
    }
}

/// Copies the result out of a DPAPI blob and releases the allocation.
unsafe fn take_blob(blob: &mut CRYPT_INTEGER_BLOB) -> Vec<u8> {
    let bytes = if blob.pbData.is_null() {
        Vec::new()
    } else {
        std::slice::from_raw_parts(blob.pbData, blob.cbData as usize).to_vec()
    };
    if !blob.pbData.is_null() {
        let _ = LocalFree(HLOCAL(blob.pbData as *mut core::ffi::c_void));
    }
    bytes
}
