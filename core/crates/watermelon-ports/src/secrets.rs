//! Secret storage port.
//!
//! Secrets never live in the database. The Windows implementation protects them
//! with DPAPI for the current user.

use async_trait::async_trait;
use thiserror::Error;

#[derive(Debug, Clone, Error)]
pub enum SecretError {
    #[error("secret store error: {0}")]
    Backend(String),
}

#[async_trait]
pub trait SecretStore: Send + Sync {
    async fn set(&self, key: &str, value: &str) -> Result<(), SecretError>;
    async fn get(&self, key: &str) -> Result<Option<String>, SecretError>;
    async fn delete(&self, key: &str) -> Result<(), SecretError>;
}
