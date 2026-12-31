//! Pipe naming.
//!
//! The pipe name is derived from the data directory so two installations with
//! different profiles never share a channel.

use std::path::Path;

/// FNV-1a over the normalized data directory.
fn digest(value: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in value.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

pub fn pipe_name(data_dir: &Path) -> String {
    // Both clients and the daemon may receive a relative or non-normalized
    // path. The name must derive from the same absolute location in every
    // process, otherwise a relative `--data-dir` would open a different pipe.
    let absolute = std::path::absolute(data_dir).unwrap_or_else(|_| data_dir.to_path_buf());
    let normalized = absolute
        .to_string_lossy()
        .replace('/', "\\")
        .to_ascii_lowercase();
    format!(r"\\.\pipe\watermelon-{:016x}", digest(&normalized))
}
