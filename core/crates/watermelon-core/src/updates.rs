//! Application updates.
//!
//! The update manifest is signed with the release Ed25519 key. The installer is
//! downloaded, verified and launched; the daemon then shuts down so the
//! installer can replace files.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use watermelon_domain::default_update_manifest_url;
use watermelon_ports::{DownloadProgress, HttpClient, LogEntry, LogLevel, Logger};
use watermelon_toolchain::{ManifestSignature, MANIFEST_FORMAT};

const MAX_INSTALLER_BYTES: u64 = 512 * 1024 * 1024;
const HASH_CHUNK_BYTES: usize = 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateManifest {
    pub format: u32,
    pub version: String,
    pub url: String,
    pub sha256: String,
    pub size: u64,
    #[serde(default)]
    pub notes: String,
}

/// A verified release description from the compiled channel.
///
/// The current version is read from the binary, never from the manifest, so a
/// manifest cannot claim that an older build is current.
#[derive(Debug, Clone)]
pub struct UpdateRelease {
    pub current_version: String,
    pub version: String,
    pub url: String,
    pub sha256: String,
    pub notes: String,
    pub available: bool,
}

pub struct UpdateService {
    http: Arc<dyn HttpClient>,
    logger: Arc<dyn Logger>,
    data_dir: PathBuf,
}

impl UpdateService {
    pub fn new(http: Arc<dyn HttpClient>, logger: Arc<dyn Logger>, data_dir: PathBuf) -> Self {
        Self {
            http,
            logger,
            data_dir,
        }
    }

    /// Fetches and verifies the update manifest of the compiled release channel.
    pub async fn check(&self) -> Result<(UpdateManifest, Vec<u8>, String), String> {
        let manifest_url = default_update_manifest_url();
        let signature_url = format!("{manifest_url}.sig");
        let raw = self
            .http
            .get_bytes(&manifest_url, 1024 * 1024)
            .await
            .map_err(|error| error.to_string())?;
        let signature = self
            .http
            .get_text(&signature_url, 16 * 1024)
            .await
            .map_err(|error| error.to_string())?;
        ManifestSignature::verify(&raw, &signature).map_err(|error| error.to_string())?;
        let manifest: UpdateManifest =
            serde_json::from_slice(&raw).map_err(|error| error.to_string())?;
        if manifest.format != MANIFEST_FORMAT {
            return Err(format!(
                "unsupported update manifest format {}",
                manifest.format
            ));
        }
        Ok((manifest, raw, signature))
    }

    /// Compares versions and reports availability.
    pub async fn info(&self) -> Result<UpdateRelease, String> {
        let current = env!("CARGO_PKG_VERSION").to_string();
        let (manifest, _, _) = self.check().await?;
        let available = compare_versions(&manifest.version, &current);
        Ok(UpdateRelease {
            current_version: current,
            version: manifest.version,
            url: manifest.url,
            sha256: manifest.sha256,
            notes: manifest.notes,
            available,
        })
    }

    /// Downloads and verifies the installer, then returns its path.
    pub async fn download(
        &self,
        expected_version: &str,
        progress: Option<DownloadProgress>,
    ) -> Result<PathBuf, String> {
        let (manifest, _, _) = self.check().await?;
        if manifest.version != expected_version {
            return Err(format!(
                "update manifest version changed: expected {expected_version}, got {}",
                manifest.version
            ));
        }

        let directory = self.data_dir.join("updates");
        std::fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
        let target = directory.join(format!("Watermelon-{}.exe", manifest.version));

        self.http
            .download_to_file(&manifest.url, &target, MAX_INSTALLER_BYTES, progress)
            .await
            .map_err(|error| error.to_string())?;

        let digest = file_sha256(&target).await?;
        if !digest.eq_ignore_ascii_case(&manifest.sha256) {
            let _ = tokio::fs::remove_file(&target).await;
            return Err(format!(
                "installer digest mismatch: expected {}, got {digest}",
                manifest.sha256
            ));
        }

        self.logger.log(
            LogEntry::new(LogLevel::Info, "updates", "installer verified")
                .field("version", manifest.version)
                .field("path", target.to_string_lossy().to_string()),
        );

        Ok(target)
    }
}

/// Hashes a file without loading it into memory.
async fn file_sha256(path: &Path) -> Result<String, String> {
    use tokio::io::AsyncReadExt;

    let mut file = tokio::fs::File::open(path)
        .await
        .map_err(|error| error.to_string())?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; HASH_CHUNK_BYTES];
    loop {
        let read = file
            .read(&mut buffer)
            .await
            .map_err(|error| error.to_string())?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Returns true when `candidate` is newer than `current`.
fn compare_versions(candidate: &str, current: &str) -> bool {
    let parse = |value: &str| -> Vec<u64> {
        value
            .split(['.', '-', '+'])
            .take(3)
            .map(|part| part.parse::<u64>().unwrap_or(0))
            .collect()
    };
    let left = parse(candidate);
    let right = parse(current);
    for index in 0..3 {
        let a = left.get(index).copied().unwrap_or(0);
        let b = right.get(index).copied().unwrap_or(0);
        if a != b {
            return a > b;
        }
    }
    false
}
