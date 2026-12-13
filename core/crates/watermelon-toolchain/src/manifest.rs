//! Toolchain manifest.
//!
//! A manifest describes one installed set: every component archive and every
//! Python wheel with its exact URL, size and SHA-256. It is produced locally by
//! the resolver from upstream metadata, stored in the database with the set and
//! never fetched from a channel: the toolchain moves independently of the
//! application and has no signed pointer to keep in sync.
//!
//! The Ed25519 helper verifies application update manifests against the
//! compiled public key.

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const MANIFEST_FORMAT: u32 = 1;

/// Ed25519 public key used to verify application update manifests.
pub const MANIFEST_PUBLIC_KEY_B64: &str = "r0CUJ0PPY7GgLm7gWuMXYh3Tqq6y8O/ZR3fMCYjb41I=";

const MAX_MANIFEST_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Debug, Clone, Error)]
pub enum ManifestError {
    #[error("manifest signature is invalid")]
    InvalidSignature,
    #[error("manifest format {found} is not supported")]
    UnsupportedFormat { found: u32 },
    #[error("manifest is malformed: {0}")]
    Malformed(String),
    #[error("manifest declares no components")]
    Empty,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComponentKind {
    /// A zip archive extracted into the component directory.
    Zip,
    /// A gzip compressed tar archive extracted into the component directory.
    TarGz,
    /// A single executable copied into the component directory.
    File,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComponentRole {
    Python,
    Deno,
    Aria2c,
    Ffmpeg,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManifestComponent {
    pub id: String,
    pub role: ComponentRole,
    pub version: String,
    pub kind: ComponentKind,
    /// File name the artifact is stored under in the download directory.
    pub file: String,
    pub url: String,
    pub sha256: String,
    pub size: u64,
    /// Path of the executable relative to the component directory.
    pub executable: String,
    pub license: String,
    pub source_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManifestPythonPackage {
    pub id: String,
    pub version: String,
    /// File name of the wheel as published. Pip validates the wheel file name,
    /// so the download must preserve the original tags.
    pub file: String,
    pub url: String,
    pub sha256: String,
    pub license: String,
    pub source_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolchainManifest {
    pub format: u32,
    pub set_id: String,
    pub created_at: String,
    pub components: Vec<ManifestComponent>,
    pub python_packages: Vec<ManifestPythonPackage>,
    /// Top level pip requirements with the exact resolved versions.
    #[serde(default)]
    pub python_install: Vec<String>,
}

impl ToolchainManifest {
    pub fn component(&self, role: ComponentRole) -> Option<&ManifestComponent> {
        self.components
            .iter()
            .find(|component| component.role == role)
    }

    pub fn python_package(&self, id: &str) -> Option<&ManifestPythonPackage> {
        let normalized = crate::policy::normalize(id);
        self.python_packages
            .iter()
            .find(|package| crate::policy::normalize(&package.id) == normalized)
    }

    /// Validates declared hashes before any download starts.
    pub fn validate_hashes(&self) -> Result<(), ManifestError> {
        if self.components.is_empty() {
            return Err(ManifestError::Empty);
        }
        for component in &self.components {
            validate_hash(&component.sha256)?;
        }
        for package in &self.python_packages {
            validate_hash(&package.sha256)?;
        }
        Ok(())
    }

    /// Serializes the manifest exactly as it is stored and re-read.
    pub fn to_bytes(&self) -> Result<Vec<u8>, ManifestError> {
        serde_json::to_vec(self).map_err(|error| ManifestError::Malformed(error.to_string()))
    }

    /// Parses a stored manifest without signature verification.
    pub fn parse(raw: &[u8]) -> Result<Self, ManifestError> {
        if raw.len() as u64 > MAX_MANIFEST_BYTES {
            return Err(ManifestError::Malformed(
                "manifest is too large".to_string(),
            ));
        }
        let manifest: Self = serde_json::from_slice(raw)
            .map_err(|error| ManifestError::Malformed(error.to_string()))?;
        if manifest.format != MANIFEST_FORMAT {
            return Err(ManifestError::UnsupportedFormat {
                found: manifest.format,
            });
        }
        Ok(manifest)
    }
}

fn validate_hash(value: &str) -> Result<(), ManifestError> {
    if value.len() != 64 || !value.chars().all(|character| character.is_ascii_hexdigit()) {
        return Err(ManifestError::Malformed(format!(
            "`{value}` is not a sha256 hex digest"
        )));
    }
    Ok(())
}

pub struct ManifestSignature;

impl ManifestSignature {
    /// Verifies a detached Ed25519 signature over the raw manifest bytes.
    pub fn verify(raw: &[u8], signature_b64: &str) -> Result<(), ManifestError> {
        verify_signature(raw, signature_b64)
    }
}

fn verify_signature(raw: &[u8], signature_b64: &str) -> Result<(), ManifestError> {
    use base64::Engine;
    use ed25519_dalek::{Signature, Verifier, VerifyingKey};

    let key_bytes = base64::engine::general_purpose::STANDARD
        .decode(MANIFEST_PUBLIC_KEY_B64)
        .map_err(|error| ManifestError::Malformed(error.to_string()))?;
    let key_array: [u8; 32] = key_bytes
        .try_into()
        .map_err(|_| ManifestError::Malformed("public key must be 32 bytes".to_string()))?;
    let key = VerifyingKey::from_bytes(&key_array)
        .map_err(|error| ManifestError::Malformed(error.to_string()))?;

    let signature_bytes = base64::engine::general_purpose::STANDARD
        .decode(signature_b64.trim())
        .map_err(|error| ManifestError::Malformed(error.to_string()))?;
    let signature = Signature::from_slice(&signature_bytes)
        .map_err(|error| ManifestError::Malformed(error.to_string()))?;

    key.verify(raw, &signature)
        .map_err(|_| ManifestError::InvalidSignature)
}
