//! Toolchain manifest format and signature verification.
//!
//! The manifest is a JSON document signed with Ed25519. The signature is
//! distributed next to it as base64. The public key is compiled into the
//! application, so a compromised host cannot serve a different toolchain.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;

pub const MANIFEST_FORMAT: u32 = 1;

/// Ed25519 public key used to verify toolchain and update manifests.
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
    pub url: String,
    pub sha256: String,
    pub size: u64,
    /// Path of the executable relative to the component directory.
    pub executable: String,
    /// Optional subdirectory inside the archive that contains the payload.
    pub archive_root: Option<String>,
    pub license: String,
    pub source_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManifestPythonPackage {
    pub id: String,
    pub version: String,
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
    /// Top level pip requirements, for example `yt-dlp==2026.11.01`.
    #[serde(default)]
    pub python_install: Vec<String>,
}

impl ToolchainManifest {
    pub fn parse_and_verify(raw: &[u8], signature_b64: &str) -> Result<Self, ManifestError> {
        if raw.len() as u64 > MAX_MANIFEST_BYTES {
            return Err(ManifestError::Malformed(
                "manifest is too large".to_string(),
            ));
        }
        verify_signature(raw, signature_b64)?;
        let manifest: Self = serde_json::from_slice(raw)
            .map_err(|error| ManifestError::Malformed(error.to_string()))?;
        if manifest.format != MANIFEST_FORMAT {
            return Err(ManifestError::UnsupportedFormat {
                found: manifest.format,
            });
        }
        if manifest.components.is_empty() {
            return Err(ManifestError::Empty);
        }
        Ok(manifest)
    }

    pub fn component(&self, role: ComponentRole) -> Option<&ManifestComponent> {
        self.components
            .iter()
            .find(|component| component.role == role)
    }

    pub fn python_package(&self, id: &str) -> Option<&ManifestPythonPackage> {
        self.python_packages.iter().find(|package| package.id == id)
    }

    /// Validates declared hashes before any download starts.
    pub fn validate_hashes(&self) -> Result<(), ManifestError> {
        for component in &self.components {
            validate_hash(&component.sha256)?;
        }
        for package in &self.python_packages {
            validate_hash(&package.sha256)?;
        }
        Ok(())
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

pub struct ToolchainSignature;

impl ToolchainSignature {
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

/// Verifies that downloaded bytes match a manifest digest.
#[allow(dead_code)]
pub fn verify_sha256(bytes: &[u8], expected_hex: &str) -> bool {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    hex::encode(digest).eq_ignore_ascii_case(expected_hex)
}
