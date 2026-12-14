//! Application updates.
//!
//! The update manifest is signed with the release Ed25519 key. The installer is
//! downloaded and verified, then handed to the daemon entry point, which starts
//! it after the core has stopped and released the application files.
//!
//! Every failure carries a stable code. The desktop translates the code into a
//! sentence the user understands; the technical detail stays in the log.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use watermelon_domain::default_update_manifest_url;
use watermelon_ports::{DownloadProgress, HttpClient, LogEntry, LogLevel, Logger};
use watermelon_toolchain::{ManifestSignature, MANIFEST_FORMAT};

const MAX_INSTALLER_BYTES: u64 = 512 * 1024 * 1024;
const HASH_CHUNK_BYTES: usize = 1024 * 1024;

/// Name of the marker written before an installer replaces the application.
///
/// The marker survives the restart. The new build reads it, keeps the window
/// covered until its data is loaded and removes it only after the client
/// confirms readiness.
pub const RESTART_MARKER: &str = "update-restart.json";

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

/// Why an update step failed.
///
/// The code is the contract with the client. The detail is diagnostics and
/// never leaves the log.
#[derive(Debug, Clone)]
pub struct UpdateFailure {
    pub code: &'static str,
    pub detail: String,
}

impl UpdateFailure {
    pub fn new(code: &'static str, detail: impl Into<String>) -> Self {
        Self {
            code,
            detail: detail.into(),
        }
    }
}

/// What the previous update left behind.
#[derive(Debug, Clone, Default)]
pub struct RestartOutcome {
    /// The marker matches the running build and waits for confirmation.
    pub pending: bool,
    /// Stable code explaining why the marker could not be honoured.
    pub error: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct RestartMarker {
    version: String,
}

/// Reads the restart marker written by the build that started the installer.
///
/// A marker from a different version means the installation did not finish: the
/// running binary is not the one the marker expects. The marker is removed and
/// the client reports the failure instead of keeping the window covered.
pub fn read_restart_marker(data_dir: &Path) -> RestartOutcome {
    let path = data_dir.join(RESTART_MARKER);
    let raw = match std::fs::read_to_string(&path) {
        Ok(raw) => raw,
        Err(_) => return RestartOutcome::default(),
    };
    // A marker written by a tool with a byte order mark must still parse: the
    // file is a tiny JSON document, not a text stream with an encoding header.
    let raw = raw.trim_start_matches('\u{feff}');
    let parsed: RestartMarker = match serde_json::from_str(raw) {
        Ok(parsed) => parsed,
        Err(_) => {
            let _ = std::fs::remove_file(&path);
            return RestartOutcome {
                pending: false,
                error: "updates.restart".to_string(),
            };
        }
    };
    if parsed.version != env!("CARGO_PKG_VERSION") {
        let _ = std::fs::remove_file(&path);
        return RestartOutcome {
            pending: false,
            error: "updates.restart".to_string(),
        };
    }
    RestartOutcome {
        pending: true,
        error: String::new(),
    }
}

/// Writes the marker that makes the next build wait for its data.
pub fn write_restart_marker(data_dir: &Path, version: &str) -> Result<(), UpdateFailure> {
    let marker = RestartMarker {
        version: version.to_string(),
    };
    let body = serde_json::to_vec(&marker)
        .map_err(|error| UpdateFailure::new("updates.restart", error.to_string()))?;
    std::fs::write(data_dir.join(RESTART_MARKER), body)
        .map_err(|error| UpdateFailure::new("updates.restart", error.to_string()))
}

/// Removes the marker once the new build has loaded its data.
pub fn clear_restart_marker(data_dir: &Path) {
    let _ = std::fs::remove_file(data_dir.join(RESTART_MARKER));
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
    pub async fn check(&self) -> Result<(UpdateManifest, Vec<u8>, String), UpdateFailure> {
        let manifest_url = default_update_manifest_url();
        let signature_url = format!("{manifest_url}.sig");
        let raw = self
            .http
            .get_bytes(&manifest_url, 1024 * 1024)
            .await
            .map_err(|error| UpdateFailure::new("updates.manifest_fetch", error.to_string()))?;
        let signature = self
            .http
            .get_text(&signature_url, 16 * 1024)
            .await
            .map_err(|error| UpdateFailure::new("updates.signature_fetch", error.to_string()))?;
        ManifestSignature::verify(&raw, &signature)
            .map_err(|error| UpdateFailure::new("updates.signature", error.to_string()))?;
        let manifest: UpdateManifest = serde_json::from_slice(&raw)
            .map_err(|error| UpdateFailure::new("updates.manifest", error.to_string()))?;
        if manifest.format != MANIFEST_FORMAT {
            return Err(UpdateFailure::new(
                "updates.format",
                format!("unsupported update manifest format {}", manifest.format),
            ));
        }
        Ok((manifest, raw, signature))
    }

    /// Compares versions and reports availability.
    pub async fn info(&self) -> Result<UpdateRelease, UpdateFailure> {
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
    ) -> Result<PathBuf, UpdateFailure> {
        let (manifest, _, _) = self.check().await?;
        if manifest.version != expected_version {
            return Err(UpdateFailure::new(
                "updates.version_changed",
                format!(
                    "update manifest version changed: expected {expected_version}, got {}",
                    manifest.version
                ),
            ));
        }

        let directory = self.data_dir.join("updates");
        std::fs::create_dir_all(&directory)
            .map_err(|error| UpdateFailure::new("updates.storage", error.to_string()))?;
        // The local name is fixed. A version string from the manifest must never
        // become a path component: a signed but malformed manifest could
        // otherwise write outside the updates directory.
        let target = directory.join("Watermelon-Setup.exe");

        self.http
            .download_to_file(&manifest.url, &target, MAX_INSTALLER_BYTES, progress)
            .await
            .map_err(|error| UpdateFailure::new("updates.download", error.to_string()))?;

        let digest = file_sha256(&target).await?;
        if !digest.eq_ignore_ascii_case(&manifest.sha256) {
            let _ = tokio::fs::remove_file(&target).await;
            return Err(UpdateFailure::new(
                "updates.digest",
                format!(
                    "installer digest mismatch: expected {}, got {digest}",
                    manifest.sha256
                ),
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
async fn file_sha256(path: &Path) -> Result<String, UpdateFailure> {
    use tokio::io::AsyncReadExt;

    let mut file = tokio::fs::File::open(path)
        .await
        .map_err(|error| UpdateFailure::new("updates.storage", error.to_string()))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; HASH_CHUNK_BYTES];
    loop {
        let read = file
            .read(&mut buffer)
            .await
            .map_err(|error| UpdateFailure::new("updates.storage", error.to_string()))?;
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
