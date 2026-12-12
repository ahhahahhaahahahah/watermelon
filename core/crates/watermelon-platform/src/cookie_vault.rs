//! Encrypted cookie jar storage.
//!
//! The vault owns the plaintext for the shortest possible window: contents are
//! decrypted when an engine call needs them and are never written to the
//! database. Files are written atomically so a crash cannot leave a truncated
//! jar behind.

use std::path::PathBuf;

use async_trait::async_trait;

use watermelon_domain::CookieJarId;
use watermelon_ports::{CookieVault, SecretError};

use crate::dpapi;

/// File marker. It makes a partially written or foreign file detectable before
/// the decryption step.
const MAGIC: &[u8; 4] = b"WMJ1";

pub struct DpapiCookieVault {
    root: PathBuf,
}

impl DpapiCookieVault {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    fn path(&self, id: CookieJarId) -> PathBuf {
        self.root.join(format!("{id}.bin"))
    }
}

#[async_trait]
impl CookieVault for DpapiCookieVault {
    async fn write(&self, id: CookieJarId, plaintext: &str) -> Result<(), SecretError> {
        tokio::fs::create_dir_all(&self.root)
            .await
            .map_err(|error| SecretError::Backend(error.to_string()))?;
        let mut payload = Vec::with_capacity(MAGIC.len() + plaintext.len());
        payload.extend_from_slice(MAGIC);
        payload.extend_from_slice(
            &dpapi::protect(plaintext.as_bytes()).map_err(SecretError::Backend)?,
        );
        let path = self.path(id);
        let temporary = path.with_extension("tmp");
        tokio::fs::write(&temporary, &payload)
            .await
            .map_err(|error| SecretError::Backend(error.to_string()))?;
        tokio::fs::rename(&temporary, &path)
            .await
            .map_err(|error| SecretError::Backend(error.to_string()))?;
        Ok(())
    }

    async fn read(&self, id: CookieJarId) -> Result<Option<String>, SecretError> {
        let path = self.path(id);
        if !path.exists() {
            return Ok(None);
        }
        let payload = tokio::fs::read(&path)
            .await
            .map_err(|error| SecretError::Backend(error.to_string()))?;
        if payload.len() <= MAGIC.len() || &payload[..MAGIC.len()] != MAGIC {
            return Err(SecretError::Backend(
                "cookie vault file has an unknown format".to_string(),
            ));
        }
        let plaintext = dpapi::unprotect(&payload[MAGIC.len()..]).map_err(SecretError::Backend)?;
        String::from_utf8(plaintext)
            .map(Some)
            .map_err(|error| SecretError::Backend(error.to_string()))
    }

    async fn remove(&self, id: CookieJarId) -> Result<(), SecretError> {
        let path = self.path(id);
        if path.exists() {
            tokio::fs::remove_file(&path)
                .await
                .map_err(|error| SecretError::Backend(error.to_string()))?;
        }
        Ok(())
    }
}
